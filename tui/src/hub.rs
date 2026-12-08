// SPDX-License-Identifier: AGPL-3.0-only

//! セッションごとの状態と、TUI から各セッションへ送るメッセージの受け箱。
//! サーバーのスレッドと UI のスレッドが共有する。

use crate::event::{Envelope, Event};
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// 1セッションが覚えておくイベント数の上限。
const MAX_EVENTS_PER_SESSION: usize = 10_000;

/// 受け取った時刻（UNIX エポックからのミリ秒）付きのイベント。
#[derive(Debug, Clone, PartialEq)]
pub struct Stamped {
    pub at_ms: u64,
    pub event: Event,
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug)]
pub struct Session {
    pub id: String,
    pub cwd: String,
    pub events: Vec<Stamped>,
    pub ended: bool,
    outbox: VecDeque<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionSummary {
    pub id: String,
    pub cwd: String,
    pub event_count: usize,
    pub ended: bool,
}

#[derive(Default)]
struct State {
    sessions: Vec<Session>,
}

impl State {
    fn session_mut(&mut self, id: &str) -> &mut Session {
        let idx = match self.sessions.iter().position(|s| s.id == id) {
            Some(i) => i,
            None => {
                self.sessions.push(Session {
                    id: id.to_owned(),
                    cwd: String::new(),
                    events: Vec::new(),
                    ended: false,
                    outbox: VecDeque::new(),
                });
                self.sessions.len() - 1
            }
        };
        &mut self.sessions[idx]
    }
}

#[derive(Clone, Default)]
pub struct Hub {
    inner: Arc<(Mutex<State>, Condvar)>,
}

impl Hub {
    pub fn new() -> Hub {
        Hub::default()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // 他スレッドのパニックで毒化しても、状態自体は使い続ける。
        self.inner.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn record(&self, env: Envelope) {
        self.record_at(env, now_ms());
    }

    pub fn record_at(&self, env: Envelope, at_ms: u64) {
        let mut state = self.lock();
        let s = state.session_mut(&env.session_id);
        if !env.cwd.is_empty() {
            s.cwd = env.cwd;
        }
        match env.event {
            Event::SessionStart { .. } => s.ended = false,
            Event::SessionEnd => s.ended = true,
            _ => {}
        }
        if s.events.len() >= MAX_EVENTS_PER_SESSION {
            s.events.remove(0);
        }
        s.events.push(Stamped {
            at_ms,
            event: env.event,
        });
    }

    /// 既知のセッションに送る。知らないセッションなら false。
    pub fn send(&self, session_id: &str, text: &str) -> bool {
        let mut state = self.lock();
        let Some(s) = state.sessions.iter_mut().find(|s| s.id == session_id) else {
            return false;
        };
        s.outbox.push_back(text.to_owned());
        drop(state);
        self.inner.1.notify_all();
        true
    }

    /// 受け箱にメッセージが入るか `timeout` が過ぎるまで待ち、溜まった分を全部取り出す。
    /// mod のロングポーリングから呼ばれる。初めて見るセッションはここで登録する。
    pub fn wait_outbox(&self, session_id: &str, timeout: Duration) -> Vec<String> {
        let deadline = Instant::now() + timeout;
        let mut state = self.lock();
        loop {
            let s = state.session_mut(session_id);
            if !s.outbox.is_empty() {
                return s.outbox.drain(..).collect();
            }
            let now = Instant::now();
            if now >= deadline {
                return Vec::new();
            }
            state = self
                .inner
                .1
                .wait_timeout(state, deadline - now)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    pub fn sessions(&self) -> Vec<SessionSummary> {
        self.lock()
            .sessions
            .iter()
            .map(|s| SessionSummary {
                id: s.id.clone(),
                cwd: s.cwd.clone(),
                event_count: s.events.len(),
                ended: s.ended,
            })
            .collect()
    }

    pub fn events(&self, session_id: &str) -> Vec<Stamped> {
        self.lock()
            .sessions
            .iter()
            .find(|s| s.id == session_id)
            .map(|s| s.events.clone())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    fn env(id: &str, event: Event) -> Envelope {
        Envelope {
            session_id: id.into(),
            cwd: "/w".into(),
            event,
        }
    }

    #[test]
    fn records_events_per_session_in_first_seen_order() {
        let hub = Hub::new();
        hub.record(env("b", Event::SessionStart { interactive: true }));
        hub.record(env("a", Event::SessionStart { interactive: true }));
        hub.record(env("b", Event::SessionEnd));
        let s = hub.sessions();
        assert_eq!(s.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["b", "a"]);
        assert_eq!((s[0].event_count, s[0].ended), (2, true));
        assert_eq!((s[1].event_count, s[1].ended), (1, false));
    }

    #[test]
    fn send_to_unknown_session_fails() {
        assert!(!Hub::new().send("nobody", "hi"));
    }

    #[test]
    fn wait_returns_queued_messages_immediately() {
        let hub = Hub::new();
        hub.record(env("s", Event::SessionStart { interactive: true }));
        assert!(hub.send("s", "one"));
        assert!(hub.send("s", "two"));
        assert_eq!(hub.wait_outbox("s", Duration::from_secs(5)), ["one", "two"]);
        assert!(hub.wait_outbox("s", Duration::from_millis(10)).is_empty());
    }

    #[test]
    fn wait_wakes_when_a_message_arrives() {
        let hub = Hub::new();
        hub.record(env("s", Event::SessionStart { interactive: true }));
        let waiter = {
            let hub = hub.clone();
            thread::spawn(move || {
                let start = Instant::now();
                (hub.wait_outbox("s", Duration::from_secs(10)), start.elapsed())
            })
        };
        thread::sleep(Duration::from_millis(50));
        hub.send("s", "hello");
        let (msgs, elapsed) = waiter.join().unwrap();
        assert_eq!(msgs, ["hello"]);
        assert!(elapsed < Duration::from_secs(5));
    }

    #[test]
    fn wait_times_out_and_registers_the_session() {
        let hub = Hub::new();
        let start = Instant::now();
        assert!(hub.wait_outbox("new", Duration::from_millis(30)).is_empty());
        assert!(start.elapsed() >= Duration::from_millis(30));
        assert!(hub.send("new", "now known"));
    }
}
