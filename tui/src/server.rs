// SPDX-License-Identifier: AGPL-3.0-only

//! Unix ソケットで mod からの HTTP を受ける。
//!
//! - `POST /events`            イベントを1件受け取る（本文は Envelope の JSON）
//! - `GET  /inbox?session=ID`  そのセッション宛てのメッセージをロングポーリングで返す
//! - `GET  /health`            生存確認

use crate::event::Envelope;
use crate::http::{self, HttpError, Request};
use crate::hub::Hub;
use crate::json::{self, Value};
use std::io::{self, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

/// ロングポーリングの既定と上限。mod 側の fetch のタイムアウトより短くしておく。
pub const DEFAULT_WAIT: Duration = Duration::from_secs(25);
pub const MAX_WAIT: Duration = Duration::from_secs(60);
/// リクエストを読み切るまでの猶予。
const READ_TIMEOUT: Duration = Duration::from_secs(5);

/// 受け取ったイベントを UI に知らせる関数。
pub type OnEnvelope = Arc<dyn Fn(&Envelope) + Send + Sync>;

pub struct Server {
    path: PathBuf,
}

impl Server {
    /// ソケットを作って受け付けを始める。別の cockpit が動いていればエラー。
    pub fn start(path: &Path, hub: Hub, on_envelope: OnEnvelope) -> io::Result<Server> {
        if path.exists() {
            if UnixStream::connect(path).is_ok() {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    format!("{} は使用中です（cockpit がもう動いていませんか？）", path.display()),
                ));
            }
            // 前回の残骸。
            std::fs::remove_file(path)?;
        }
        let listener = UnixListener::bind(path)?;
        // 自分のユーザーだけが読み書きできるようにする。
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        thread::Builder::new().name("cockpit-accept".into()).spawn(move || {
            for conn in listener.incoming() {
                let Ok(stream) = conn else { continue };
                let hub = hub.clone();
                let on_envelope = on_envelope.clone();
                let _ = thread::Builder::new()
                    .name("cockpit-conn".into())
                    .spawn(move || handle(stream, &hub, &on_envelope));
            }
        })?;
        Ok(Server { path: path.to_owned() })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn handle(stream: UnixStream, hub: &Hub, on_envelope: &OnEnvelope) {
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let Ok(write_half) = stream.try_clone() else { return };
    let mut reader = BufReader::new(stream);
    let (status, body) = match http::read_request(&mut reader) {
        Ok(req) => route(&req, hub, on_envelope),
        Err(HttpError::TooLarge) => (413, error_body("request too large")),
        Err(HttpError::Malformed(m)) => (400, error_body(m)),
        Err(HttpError::Io(_)) => return,
    };
    let mut w = write_half;
    let _ = http::write_response(&mut w, status, "application/json", body.as_bytes());
}

fn error_body(message: &str) -> String {
    json::to_string(&Value::object([("error", Value::from(message))]))
}

pub fn route(req: &Request, hub: &Hub, on_envelope: &OnEnvelope) -> (u16, String) {
    match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/events") => {
            let Ok(text) = std::str::from_utf8(&req.body) else {
                return (400, error_body("body is not UTF-8"));
            };
            let parsed = json::parse(text)
                .map_err(|e| e.to_string())
                .and_then(|v| Envelope::from_json(&v));
            match parsed {
                Ok(env) => {
                    on_envelope(&env);
                    hub.record(env);
                    (204, String::new())
                }
                Err(e) => (400, error_body(&e)),
            }
        }
        ("GET", "/inbox") => {
            let Some(session) = req.query_param("session").filter(|s| !s.is_empty()) else {
                return (400, error_body("missing `session`"));
            };
            let wait = req
                .query_param("wait")
                .and_then(|w| w.parse::<u64>().ok())
                .map(Duration::from_millis)
                .unwrap_or(DEFAULT_WAIT)
                .min(MAX_WAIT);
            let messages = hub.wait_outbox(session, wait);
            let body = Value::object([(
                "messages",
                Value::Array(messages.into_iter().map(Value::String).collect()),
            )]);
            (200, json::to_string(&body))
        }
        ("GET", "/health") => (200, r#"{"ok":true}"#.to_owned()),
        (_, "/events" | "/inbox" | "/health") => (405, error_body("method not allowed")),
        _ => (404, error_body("not found")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(method: &str, path: &str, query: &[(&str, &str)], body: &str) -> Request {
        Request {
            method: method.into(),
            path: path.into(),
            query: query.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            body: body.as_bytes().to_vec(),
        }
    }

    fn noop() -> OnEnvelope {
        Arc::new(|_| {})
    }

    #[test]
    fn routes_events_and_inbox() {
        let hub = Hub::new();
        let ev = r#"{"session":{"id":"s","cwd":"/w"},"event":{"kind":"session.start","interactive":true}}"#;
        assert_eq!(route(&req("POST", "/events", &[], ev), &hub, &noop()).0, 204);
        hub.send("s", "hi");
        let (status, body) = route(
            &req("GET", "/inbox", &[("session", "s"), ("wait", "10")], ""),
            &hub,
            &noop(),
        );
        assert_eq!((status, body.as_str()), (200, r#"{"messages":["hi"]}"#));
    }

    #[test]
    fn rejects_bad_input() {
        let hub = Hub::new();
        assert_eq!(route(&req("POST", "/events", &[], "{"), &hub, &noop()).0, 400);
        assert_eq!(
            route(
                &req("POST", "/events", &[], r#"{"session":{"id":"s"},"event":{"kind":"?"}}"#),
                &hub,
                &noop()
            )
            .0,
            400
        );
        assert_eq!(route(&req("GET", "/inbox", &[], ""), &hub, &noop()).0, 400);
        assert_eq!(route(&req("GET", "/events", &[], ""), &hub, &noop()).0, 405);
        assert_eq!(route(&req("GET", "/nope", &[], ""), &hub, &noop()).0, 404);
    }
}
