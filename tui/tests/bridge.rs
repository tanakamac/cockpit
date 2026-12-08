// SPDX-License-Identifier: AGPL-3.0-only

//! mod の役をするクライアントで、本物の Unix ソケット越しにやり取りを確かめる。

use cockpit::event::Event;
use cockpit::hub::Hub;
use cockpit::json::{self, Value};
use cockpit::server::{OnEnvelope, Server};
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

fn temp_socket(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("cockpit-test-{}-{name}.sock", std::process::id()))
}

/// mod の `$.http.fetch(url, { socketPath })` と同じ形のリクエストを送る。
fn fetch(path: &Path, method: &str, target: &str, body: &str) -> (u16, String) {
    let mut s = UnixStream::connect(path).expect("connect");
    write!(s, "{method} {target} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    let mut raw = String::new();
    s.read_to_string(&mut raw).unwrap();
    let (head, body) = raw.split_once("\r\n\r\n").expect("response head");
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, body.to_owned())
}

fn post_event(path: &Path, session: &str, event: &str) -> u16 {
    fetch(
        path,
        "POST",
        "/events",
        &format!(r#"{{"session":{{"id":"{session}","cwd":"/work/demo"}},"event":{event}}}"#),
    )
    .0
}

fn start(name: &str) -> (Server, Hub, Arc<Mutex<Vec<String>>>) {
    let hub = Hub::new();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    let on: OnEnvelope = Arc::new(move |env| sink.lock().unwrap().push(env.event.describe()));
    let server = Server::start(&temp_socket(name), hub.clone(), on).expect("start");
    (server, hub, seen)
}

#[test]
fn events_flow_in_and_messages_flow_out() {
    let (server, hub, seen) = start("flow");
    let path = server.path().to_owned();

    assert_eq!(
        post_event(&path, "s1", r#"{"kind":"session.start","interactive":true}"#),
        204
    );
    assert_eq!(
        post_event(
            &path,
            "s1",
            r#"{"kind":"agent.spawn","agentId":"agent-42","agentType":"Explore","model":"haiku","description":"探す"}"#
        ),
        204
    );
    assert_eq!(
        post_event(
            &path,
            "s1",
            r#"{"kind":"turn.complete","agentId":"agent-42","reason":"answer","durationMs":2000}"#
        ),
        204
    );
    assert_eq!(seen.lock().unwrap().len(), 3);
    assert!(matches!(hub.events("s1")[1].event, Event::AgentSpawn { .. }));

    // mod のロングポーリング：TUI がメッセージを入れたら待たずに返る。
    let poller = {
        let path = path.clone();
        thread::spawn(move || {
            let start = Instant::now();
            let r = fetch(&path, "GET", "/inbox?session=s1&wait=20000", "");
            (r, start.elapsed())
        })
    };
    thread::sleep(Duration::from_millis(100));
    assert!(hub.send("s1", "テストを書いて"));
    let ((status, body), elapsed) = poller.join().unwrap();
    assert_eq!(status, 200);
    assert!(
        elapsed < Duration::from_secs(10),
        "long poll should wake early, took {elapsed:?}"
    );
    let messages = json::parse(&body).unwrap();
    assert_eq!(
        messages.get("messages"),
        Some(&Value::Array(vec![Value::from("テストを書いて")]))
    );
}

#[test]
fn long_poll_times_out_with_an_empty_list() {
    let (server, _hub, _) = start("timeout");
    let start = Instant::now();
    let (status, body) = fetch(server.path(), "GET", "/inbox?session=quiet&wait=200", "");
    assert_eq!((status, body.as_str()), (200, r#"{"messages":[]}"#));
    assert!(start.elapsed() >= Duration::from_millis(200));
}

#[test]
fn bad_events_are_rejected_without_breaking_the_server() {
    let (server, hub, _) = start("bad");
    let path = server.path().to_owned();
    assert_eq!(fetch(&path, "POST", "/events", "not json").0, 400);
    assert_eq!(post_event(&path, "s", r#"{"kind":"mystery"}"#), 400);
    assert_eq!(fetch(&path, "GET", "/health", "").0, 200);
    assert!(hub.sessions().is_empty());
}

#[test]
fn socket_is_private_and_cleaned_up() {
    let (server, _, _) = start("perm");
    let path = server.path().to_owned();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    drop(server);
    assert!(!path.exists());
}

#[test]
fn refuses_to_start_twice_but_replaces_a_stale_socket() {
    let path = temp_socket("twice");
    let _ = std::fs::remove_file(&path);
    let noop: OnEnvelope = Arc::new(|_| {});
    let first = Server::start(&path, Hub::new(), noop.clone()).unwrap();
    assert!(Server::start(&path, Hub::new(), noop.clone()).is_err());
    drop(first);

    // 落ちたプロセスが残したソケットファイルは置き換える。
    std::os::unix::net::UnixListener::bind(&path).map(drop).unwrap();
    assert!(path.exists());
    let again = Server::start(&path, Hub::new(), noop).unwrap();
    assert_eq!(fetch(again.path(), "GET", "/health", "").0, 200);
}
