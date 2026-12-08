// SPDX-License-Identifier: AGPL-3.0-only

//! 時刻付きイベントの列から、1セッション分の作業グラフを組み立てる。
//!
//! - ノード：main（メインループ）と、サブエージェントの種類ごとの箱
//! - 行：上から下へ進む段。同じ親から重なった時間に起動したものは同じ段に並べる（並列）
//! - ループ：同じ親が同じ種類のサブエージェントを、前の回が終わってから再び起動したら
//!   新しい箱を作らず「周回」として畳む（↻ ×N）
//! - ハーネス：各ノードが実行したツールとその結果（◐ 実行中 / ✓ OK / ✕ NG）

use crate::event::Event;
use crate::hub::Stamped;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Running,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolMark {
    pub tool: String,
    pub call_id: String,
    pub status: Status,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Round {
    pub agent_id: Option<String>,
    pub status: Status,
    pub started_ms: u64,
    pub ended_ms: Option<u64>,
    pub tools: Vec<ToolMark>,
}

impl Round {
    fn new(agent_id: Option<String>, at: u64) -> Round {
        Round {
            agent_id,
            status: Status::Running,
            started_ms: at,
            ended_ms: None,
            tools: Vec::new(),
        }
    }

    /// 周回の結果：最後に終わったツールが NG なら NG、そうでなければ完了。
    fn finish(&mut self, at: u64) {
        let last_done = self.tools.iter().rev().find(|t| t.status != Status::Running);
        self.status = match last_done {
            Some(t) if t.status == Status::Failed => Status::Failed,
            _ => Status::Done,
        };
        self.ended_ms = Some(at);
        for t in &mut self.tools {
            if t.status == Status::Running {
                t.status = Status::Done;
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// `main`、またはサブエージェントの種類（Explore など）。
    pub label: String,
    pub description: String,
    pub model: Option<String>,
    /// 親ノードの番号。main は None。
    pub parent: Option<usize>,
    pub rounds: Vec<Round>,
}

impl Node {
    pub fn current(&self) -> &Round {
        self.rounds.last().expect("a node always has a round")
    }

    fn current_mut(&mut self) -> &mut Round {
        self.rounds.last_mut().expect("a node always has a round")
    }

    pub fn status(&self) -> Status {
        self.current().status
    }

    pub fn is_main(&self) -> bool {
        self.parent.is_none()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionGraph {
    pub id: String,
    pub cwd: String,
    pub ended: bool,
    pub nodes: Vec<Node>,
    /// 上から順の段。各段はノード番号の並び。
    pub rows: Vec<Vec<usize>>,
    pub started_ms: u64,
}

pub const MAIN: usize = 0;
/// 1周の中で覚えておくツールの数。
const MAX_TOOLS_PER_ROUND: usize = 50;

impl SessionGraph {
    pub fn status(&self) -> Status {
        if self.nodes.iter().any(|n| n.status() == Status::Running) {
            Status::Running
        } else if self.nodes.iter().any(|n| n.status() == Status::Failed) {
            Status::Failed
        } else {
            Status::Done
        }
    }

    /// 上から下、左から右の順に並べたノード番号。キーボードでの移動順。
    pub fn order(&self) -> Vec<usize> {
        self.rows.iter().flatten().copied().collect()
    }
}

pub fn build(id: &str, cwd: &str, events: &[Stamped]) -> SessionGraph {
    let started_ms = events.first().map_or(0, |e| e.at_ms);
    let mut main_round = Round::new(None, started_ms);
    main_round.status = Status::Done;
    let mut g = SessionGraph {
        id: id.to_owned(),
        cwd: cwd.to_owned(),
        ended: false,
        nodes: vec![Node {
            label: "main".into(),
            description: String::new(),
            model: None,
            parent: None,
            rounds: vec![main_round],
        }],
        rows: vec![vec![MAIN]],
        started_ms,
    };
    let mut by_agent: HashMap<String, usize> = HashMap::new();

    for Stamped { at_ms: at, event } in events {
        let at = *at;
        match event {
            Event::SessionStart { .. } => g.ended = false,
            Event::SessionEnd => {
                g.ended = true;
                for n in &mut g.nodes {
                    if n.status() == Status::Running {
                        n.current_mut().finish(at);
                    }
                }
            }
            Event::AgentSpawn {
                agent,
                parent,
                agent_type,
                description,
                model,
            } => {
                let parent_idx = parent.as_ref().and_then(|p| by_agent.get(p).copied()).unwrap_or(MAIN);
                wake(&mut g.nodes[parent_idx], at);
                let idx = spawn(&mut g, parent_idx, agent_type, at, agent.clone());
                let n = &mut g.nodes[idx];
                if !description.is_empty() {
                    n.description = description.clone();
                }
                if model.is_some() {
                    n.model = model.clone();
                }
                if let Some(a) = agent {
                    by_agent.insert(a.clone(), idx);
                }
            }
            Event::ToolCall { agent, tool, call_id } => {
                if let Some(idx) = node_of(&by_agent, agent) {
                    let n = &mut g.nodes[idx];
                    wake(n, at);
                    let tools = &mut n.current_mut().tools;
                    if tools.len() >= MAX_TOOLS_PER_ROUND {
                        tools.remove(0);
                    }
                    tools.push(ToolMark {
                        tool: tool.clone(),
                        call_id: call_id.clone(),
                        status: Status::Running,
                    });
                }
            }
            Event::ToolDone { agent, call_id, ok, .. } => {
                if let Some(idx) = node_of(&by_agent, agent) {
                    let round = g.nodes[idx].current_mut();
                    if let Some(t) = round.tools.iter_mut().rev().find(|t| &t.call_id == call_id) {
                        t.status = if *ok { Status::Done } else { Status::Failed };
                    }
                }
            }
            Event::TurnComplete { agent, .. } => {
                if let Some(idx) = node_of(&by_agent, agent) {
                    let n = &mut g.nodes[idx];
                    if n.status() == Status::Running {
                        n.current_mut().finish(at);
                    }
                }
            }
        }
    }
    g
}

/// エージェント ID からノード番号へ。ID なしは main、知らない ID は無視する。
fn node_of(by_agent: &HashMap<String, usize>, agent: &Option<String>) -> Option<usize> {
    match agent {
        None => Some(MAIN),
        Some(id) => by_agent.get(id).copied(),
    }
}

/// main は待機中から動き出す。動いていなければ新しい周回として数えずに状態だけ戻す。
fn wake(n: &mut Node, at: u64) {
    if n.is_main() && n.status() != Status::Running {
        let r = n.current_mut();
        r.status = Status::Running;
        r.ended_ms = None;
        r.started_ms = at;
        r.tools.clear();
    }
}

fn spawn(g: &mut SessionGraph, parent: usize, agent_type: &str, at: u64, agent: Option<String>) -> usize {
    // 同じ親・同じ種類で、前の回が終わっているものがあれば周回として畳む。
    let again = g
        .nodes
        .iter()
        .position(|n| n.parent == Some(parent) && n.label == agent_type && n.status() != Status::Running);
    if let Some(idx) = again {
        g.nodes[idx].rounds.push(Round::new(agent, at));
        return idx;
    }

    let idx = g.nodes.len();
    g.nodes.push(Node {
        label: agent_type.to_owned(),
        description: String::new(),
        model: None,
        parent: Some(parent),
        rounds: vec![Round::new(agent, at)],
    });
    // 同じ親の兄弟が最後の段でまだ動いていれば、並列として同じ段に入れる。
    let last = g.rows.last().expect("rows start with main");
    let parallel = last
        .iter()
        .any(|&i| g.nodes[i].parent == Some(parent) && g.nodes[i].status() == Status::Running);
    if parallel {
        g.rows.last_mut().expect("non-empty").push(idx);
    } else {
        g.rows.push(vec![idx]);
    }
    idx
}

#[cfg(test)]
mod tests {
    use super::*;

    /// テスト用にイベント列を短く書くための小さな DSL。
    struct Script {
        t: u64,
        out: Vec<Stamped>,
    }

    impl Script {
        fn new() -> Script {
            Script {
                t: 1_000,
                out: Vec::new(),
            }
        }
        fn at(&mut self, dt: u64, event: Event) -> &mut Self {
            self.t += dt;
            self.out.push(Stamped { at_ms: self.t, event });
            self
        }
        fn spawn(&mut self, id: &str, ty: &str) -> &mut Self {
            self.at(
                10,
                Event::AgentSpawn {
                    agent: Some(id.into()),
                    parent: None,
                    agent_type: ty.into(),
                    description: format!("{ty} の仕事"),
                    model: Some("sonnet".into()),
                },
            )
        }
        fn tool(&mut self, id: Option<&str>, call: &str, ok: Option<bool>) -> &mut Self {
            let agent = id.map(str::to_owned);
            self.at(
                10,
                Event::ToolCall {
                    agent: agent.clone(),
                    tool: "Bash".into(),
                    call_id: call.into(),
                },
            );
            if let Some(ok) = ok {
                self.at(
                    10,
                    Event::ToolDone {
                        agent,
                        tool: "Bash".into(),
                        call_id: call.into(),
                        ok,
                    },
                );
            }
            self
        }
        fn done(&mut self, id: Option<&str>) -> &mut Self {
            self.at(
                10,
                Event::TurnComplete {
                    agent: id.map(str::to_owned),
                    reason: "answer".into(),
                    duration_ms: 10,
                },
            )
        }
        fn graph(&self) -> SessionGraph {
            build("s", "/w", &self.out)
        }
    }

    fn labels(g: &SessionGraph) -> Vec<Vec<&str>> {
        g.rows
            .iter()
            .map(|r| r.iter().map(|&i| g.nodes[i].label.as_str()).collect())
            .collect()
    }

    #[test]
    fn sequential_agents_stack_vertically() {
        let g = Script::new()
            .spawn("a1", "Explore")
            .done(Some("a1"))
            .spawn("a2", "Plan")
            .done(Some("a2"))
            .done(None)
            .graph();
        assert_eq!(labels(&g), [vec!["main"], vec!["Explore"], vec!["Plan"]]);
        assert_eq!(g.status(), Status::Done);
    }

    #[test]
    fn overlapping_siblings_share_a_row() {
        let g = Script::new()
            .spawn("a1", "impl-api")
            .spawn("a2", "impl-ui")
            .done(Some("a2"))
            .graph();
        assert_eq!(labels(&g), [vec!["main"], vec!["impl-api", "impl-ui"]]);
        assert_eq!(g.nodes[1].status(), Status::Running);
        assert_eq!(g.nodes[2].status(), Status::Done);
        assert_eq!(g.nodes[MAIN].status(), Status::Running);
        assert_eq!(g.order(), [0, 1, 2]);
    }

    #[test]
    fn repeated_agent_type_folds_into_rounds() {
        let mut s = Script::new();
        for (i, ok) in [false, false, true].into_iter().enumerate() {
            let id = format!("w{i}");
            s.spawn(&id, "worker")
                .tool(Some(&id), &format!("c{i}"), Some(ok))
                .done(Some(&id));
        }
        let g = s.graph();
        assert_eq!(labels(&g), [vec!["main"], vec!["worker"]]);
        let rounds: Vec<Status> = g.nodes[1].rounds.iter().map(|r| r.status).collect();
        assert_eq!(rounds, [Status::Failed, Status::Failed, Status::Done]);
    }

    #[test]
    fn tools_are_tracked_per_round_and_main() {
        let g = Script::new()
            .tool(None, "m1", Some(true))
            .spawn("a1", "Explore")
            .tool(Some("a1"), "t1", None)
            .graph();
        assert_eq!(g.nodes[MAIN].current().tools.len(), 1);
        assert_eq!(
            g.nodes[1].current().tools,
            [ToolMark {
                tool: "Bash".into(),
                call_id: "t1".into(),
                status: Status::Running
            }]
        );
    }

    #[test]
    fn nested_spawns_attach_to_their_parent() {
        let mut s = Script::new();
        s.spawn("a1", "lead");
        s.at(
            10,
            Event::AgentSpawn {
                agent: Some("b1".into()),
                parent: Some("a1".into()),
                agent_type: "helper".into(),
                description: String::new(),
                model: None,
            },
        );
        let g = s.graph();
        assert_eq!(g.nodes[2].parent, Some(1));
        assert_eq!(labels(&g), [vec!["main"], vec!["lead"], vec!["helper"]]);
    }

    #[test]
    fn session_end_settles_everything() {
        let g = Script::new()
            .spawn("a1", "Explore")
            .tool(Some("a1"), "t", None)
            .at(10, Event::SessionEnd)
            .graph();
        assert!(g.ended);
        assert_eq!(g.status(), Status::Done);
        assert_eq!(g.nodes[1].current().tools[0].status, Status::Done);
    }

    #[test]
    fn unknown_agents_are_ignored() {
        let g = Script::new().tool(Some("ghost"), "t", Some(false)).graph();
        assert_eq!(g.nodes.len(), 1);
        assert_eq!(g.status(), Status::Done);
    }
}
