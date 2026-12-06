// SPDX-License-Identifier: AGPL-3.0-only

//! 正規化したイベント型。どの入力（いまは cockpit-bridge mod）から来ても、この1つの型にそろえる。

use crate::json::Value;

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    SessionStart {
        interactive: bool,
    },
    SessionEnd,
    /// サブエージェントの起動。`parent` が None ならメインループから。
    AgentSpawn {
        agent: Option<String>,
        parent: Option<String>,
        agent_type: String,
        description: String,
        model: Option<String>,
    },
    ToolCall {
        agent: Option<String>,
        tool: String,
        call_id: String,
    },
    ToolDone {
        agent: Option<String>,
        tool: String,
        call_id: String,
        ok: bool,
    },
    /// ターンの終了。`agent` が None ならメインループ。
    TurnComplete {
        agent: Option<String>,
        reason: String,
        duration_ms: u64,
    },
}

/// mod から届く電文：どのセッションで何が起きたか。
#[derive(Debug, Clone, PartialEq)]
pub struct Envelope {
    pub session_id: String,
    pub cwd: String,
    pub event: Event,
}

fn opt_str(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn req_str(v: &Value, key: &str) -> Result<String, String> {
    opt_str(v, key).ok_or_else(|| format!("missing string field `{key}`"))
}

impl Envelope {
    pub fn from_json(v: &Value) -> Result<Envelope, String> {
        let session = v.get("session").ok_or("missing `session`")?;
        let e = v.get("event").ok_or("missing `event`")?;
        let kind = req_str(e, "kind")?;
        let event = match kind.as_str() {
            "session.start" => Event::SessionStart {
                interactive: e.get("interactive").and_then(Value::as_bool).unwrap_or(false),
            },
            "session.end" => Event::SessionEnd,
            "agent.spawn" => Event::AgentSpawn {
                agent: opt_str(e, "agentId"),
                parent: opt_str(e, "parentId"),
                agent_type: req_str(e, "agentType")?,
                description: opt_str(e, "description").unwrap_or_default(),
                model: opt_str(e, "model"),
            },
            "tool.call" => Event::ToolCall {
                agent: opt_str(e, "agentId"),
                tool: req_str(e, "tool")?,
                call_id: req_str(e, "callId")?,
            },
            "tool.done" => Event::ToolDone {
                agent: opt_str(e, "agentId"),
                tool: req_str(e, "tool")?,
                call_id: req_str(e, "callId")?,
                ok: e.get("ok").and_then(Value::as_bool).ok_or("missing bool field `ok`")?,
            },
            "turn.complete" => Event::TurnComplete {
                agent: opt_str(e, "agentId"),
                reason: req_str(e, "reason")?,
                duration_ms: e
                    .get("durationMs")
                    .and_then(Value::as_f64)
                    .map(|n| n.max(0.0) as u64)
                    .unwrap_or(0),
            },
            other => return Err(format!("unknown event kind `{other}`")),
        };
        Ok(Envelope {
            session_id: req_str(session, "id")?,
            cwd: opt_str(session, "cwd").unwrap_or_default(),
            event,
        })
    }
}

fn who(agent: &Option<String>) -> String {
    match agent {
        Some(id) => format!("agent:{}", short(id)),
        None => "main".to_owned(),
    }
}

pub fn short(id: &str) -> &str {
    let end = id.char_indices().nth(8).map_or(id.len(), |(i, _)| i);
    &id[..end]
}

impl Event {
    /// 1行の説明文。いまの行表示 UI と、テストで使う。
    pub fn describe(&self) -> String {
        match self {
            Event::SessionStart { interactive } => {
                format!("セッション開始{}", if *interactive { "" } else { "（非対話）" })
            }
            Event::SessionEnd => "セッション終了".to_owned(),
            Event::AgentSpawn {
                agent,
                parent,
                agent_type,
                description,
                model,
            } => format!(
                "{} → サブエージェント起動 {agent_type}{} {}{}",
                who(parent),
                model.as_deref().map(|m| format!(" ({m})")).unwrap_or_default(),
                agent.as_deref().map(|a| format!("[{}]", short(a))).unwrap_or_default(),
                if description.is_empty() {
                    String::new()
                } else {
                    format!(" 「{description}」")
                },
            ),
            Event::ToolCall { agent, tool, .. } => format!("{} ◐ {tool}", who(agent)),
            Event::ToolDone { agent, tool, ok, .. } => format!("{} {} {tool}", who(agent), if *ok { "✓" } else { "✕" }),
            Event::TurnComplete {
                agent,
                reason,
                duration_ms,
            } => {
                format!(
                    "{} ターン終了 ({reason}, {:.1}s)",
                    who(agent),
                    *duration_ms as f64 / 1000.0
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    fn env(src: &str) -> Result<Envelope, String> {
        Envelope::from_json(&parse(src).unwrap())
    }

    #[test]
    fn parses_each_kind() {
        let e = env(r#"{"session":{"id":"s1","cwd":"/w"},"event":{"kind":"agent.spawn","agentId":"a123456789","agentType":"Explore","description":"調査","model":"haiku"}}"#).unwrap();
        assert_eq!(e.session_id, "s1");
        assert_eq!(e.cwd, "/w");
        assert_eq!(
            e.event.describe(),
            "main → サブエージェント起動 Explore (haiku) [a1234567] 「調査」"
        );

        let e = env(r#"{"session":{"id":"s1"},"event":{"kind":"tool.done","agentId":"a1","tool":"Bash","callId":"c","ok":false}}"#).unwrap();
        assert_eq!(e.event.describe(), "agent:a1 ✕ Bash");

        let e = env(r#"{"session":{"id":"s1"},"event":{"kind":"turn.complete","reason":"answer","durationMs":1500}}"#)
            .unwrap();
        assert_eq!(
            e.event,
            Event::TurnComplete {
                agent: None,
                reason: "answer".into(),
                duration_ms: 1500
            }
        );

        let e = env(r#"{"session":{"id":"s1"},"event":{"kind":"session.start","interactive":true}}"#).unwrap();
        assert_eq!(e.event.describe(), "セッション開始");
    }

    #[test]
    fn rejects_incomplete_envelopes() {
        assert!(env(r#"{"event":{"kind":"session.end"}}"#).is_err());
        assert!(env(r#"{"session":{"id":""},"event":{"kind":"session.end"}}"#).is_err());
        assert!(env(r#"{"session":{"id":"s"},"event":{"kind":"nope"}}"#).is_err());
        assert!(env(r#"{"session":{"id":"s"},"event":{"kind":"tool.done","tool":"Bash","callId":"c"}}"#).is_err());
    }

    #[test]
    fn shortens_ids_on_char_boundaries() {
        assert_eq!(short("abcdefghijk"), "abcdefgh");
        assert_eq!(short("あいう"), "あいう");
    }
}
