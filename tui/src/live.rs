// SPDX-License-Identifier: AGPL-3.0-only

//! 実行中のセッションのイベント列から作業グラフを組み立てる。
//!
//! - main（メインセッション）と、起動されたエージェントごとのノード（名前があれば名前、なければ種類）
//! - 起動（Spawn）：親 → 子
//! - 時間の前後（Then）：同じ親から、前の組が終わってから次を起動したら、前の組 → 次。
//!   重なった時間に起動したものは同じ組（並列）
//! - 同じノードがもう一度起動されたら、新しい箱を作らず周回（Visit）を足す。
//!   その結果、A → B → A のような往復は Then の閉路になり、配置でループとして畳まれる

use crate::defs::Role;
use crate::event::Event;
use crate::graph::{EdgeKind, Graph, Node, State, Tool, Visit};
use crate::hub::Stamped;
use std::collections::HashMap;
use std::path::Path;

pub const MAIN: usize = 0;
/// 1周の中で覚えておくツールの数。
const MAX_TOOLS_PER_VISIT: usize = 50;

#[derive(Default)]
struct Waves {
    /// 親ごとの、ひとつ前の組と今の組。
    prev: HashMap<usize, Vec<usize>>,
    cur: HashMap<usize, Vec<usize>>,
}

pub fn build(id: &str, cwd: &str, events: &[Stamped]) -> Graph {
    let dir = Path::new(cwd).file_name().and_then(|n| n.to_str()).unwrap_or("");
    let mut g = Graph::new(id, if dir.is_empty() { crate::event::short(id) } else { dir });
    g.subtitle = crate::event::short(id).to_owned();
    g.started_ms = events.first().map_or(0, |e| e.at_ms);
    let mut main = Node::new("main", "main", Role::Main);
    main.does = "全体を指揮するオーケストレーター".into();
    g.add(main);
    let mut by_agent: HashMap<String, usize> = HashMap::new();
    let mut waves = Waves::default();

    for Stamped { at_ms: at, event } in events {
        let at = *at;
        match event {
            Event::SessionStart { .. } => g.ended = false,
            Event::SessionEnd => {
                g.ended = true;
                for n in &mut g.nodes {
                    if let Some(v) = n.current_mut().filter(|v| v.state == State::Running) {
                        v.finish(at);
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
                wake(&mut g, parent_idx, at);
                let idx = spawn(&mut g, &mut waves, parent_idx, agent_type, at, agent.clone());
                let n = &mut g.nodes[idx];
                if !description.is_empty() {
                    n.does = description.clone();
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
                    wake(&mut g, idx, at);
                    if let Some(v) = g.nodes[idx].current_mut() {
                        if v.tools.len() >= MAX_TOOLS_PER_VISIT {
                            v.tools.remove(0);
                        }
                        v.tools.push(Tool {
                            name: tool.clone(),
                            call_id: call_id.clone(),
                            state: State::Running,
                        });
                    }
                }
            }
            Event::ToolDone { agent, call_id, ok, .. } => {
                if let Some(t) = node_of(&by_agent, agent)
                    .and_then(|idx| g.nodes[idx].current_mut())
                    .and_then(|v| v.tools.iter_mut().rev().find(|t| &t.call_id == call_id))
                {
                    t.state = if *ok { State::Done } else { State::Failed };
                }
            }
            Event::TurnComplete { agent, .. } => {
                if let Some(v) = node_of(&by_agent, agent)
                    .and_then(|idx| g.nodes[idx].current_mut())
                    .filter(|v| v.state == State::Running)
                {
                    v.finish(at);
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

/// main は待機中から動き出す。周回としては数えない（main の「周回」は意味を持たないため）。
fn wake(g: &mut Graph, idx: usize, at: u64) {
    let n = &mut g.nodes[idx];
    if n.is_main() && n.state() != State::Running {
        n.visits.clear();
        n.visits.push(Visit::start(None, at));
    }
}

fn spawn(g: &mut Graph, waves: &mut Waves, parent: usize, agent_type: &str, at: u64, agent: Option<String>) -> usize {
    let existing = g.find(agent_type).filter(|&i| g.nodes[i].state() != State::Running);
    let idx = match existing {
        Some(i) => {
            g.nodes[i].visits.push(Visit::start(agent, at));
            i
        }
        None => {
            // 同じ種類が並列で動いているときは、別の箱にする（名前に番号を付ける）。
            let mut key = agent_type.to_owned();
            let mut k = 2;
            while g.find(&key).is_some() {
                key = format!("{agent_type}#{k}");
                k += 1;
            }
            let mut n = Node::new(&key, agent_type, Role::Agent(agent_type.to_owned()));
            n.visits.push(Visit::start(agent, at));
            g.add(n)
        }
    };
    g.link(parent, idx, EdgeKind::Spawn);

    // 今の組がまだ動いていれば並列として加わる。そうでなければ新しい組を始める。
    let cur = waves.cur.entry(parent).or_default();
    let busy = cur.iter().any(|&i| i != idx && g.nodes[i].state() == State::Running);
    if !busy && !cur.is_empty() {
        let finished = std::mem::take(cur);
        waves.prev.insert(parent, finished);
    }
    let cur = waves.cur.entry(parent).or_default();
    if !cur.contains(&idx) {
        cur.push(idx);
    }
    // 前の組に自分も入っていたなら、同じ組み合わせの繰り返し（並列の周回）なので線は引かない。
    let prev = waves.prev.get(&parent).cloned().unwrap_or_default();
    if !prev.contains(&idx) {
        for p in prev {
            g.link(p, idx, EdgeKind::Then);
        }
    }
    idx
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{Block, layout};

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
        fn at(&mut self, event: Event) -> &mut Self {
            self.t += 10;
            self.out.push(Stamped { at_ms: self.t, event });
            self
        }
        fn spawn(&mut self, id: &str, ty: &str) -> &mut Self {
            self.at(Event::AgentSpawn {
                agent: Some(id.into()),
                parent: None,
                agent_type: ty.into(),
                description: format!("{ty} の仕事"),
                model: Some("sonnet".into()),
            })
        }
        fn tool(&mut self, id: Option<&str>, call: &str, ok: Option<bool>) -> &mut Self {
            let agent = id.map(str::to_owned);
            self.at(Event::ToolCall {
                agent: agent.clone(),
                tool: "Bash".into(),
                call_id: call.into(),
            });
            if let Some(ok) = ok {
                self.at(Event::ToolDone {
                    agent,
                    tool: "Bash".into(),
                    call_id: call.into(),
                    ok,
                });
            }
            self
        }
        fn done(&mut self, id: Option<&str>) -> &mut Self {
            self.at(Event::TurnComplete {
                agent: id.map(str::to_owned),
                reason: "answer".into(),
                duration_ms: 10,
            })
        }
        fn graph(&self) -> Graph {
            build("s", "/w/proj", &self.out)
        }
    }

    fn rows(g: &Graph) -> Vec<Vec<String>> {
        layout(g)
            .iter()
            .map(|r| {
                r.iter()
                    .map(|b| match b {
                        Block::One(i) => g.nodes[*i].key.clone(),
                        Block::Loop(m) => format!(
                            "↻{}",
                            m.iter().map(|&i| g.nodes[i].key.as_str()).collect::<Vec<_>>().join("+")
                        ),
                    })
                    .collect()
            })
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
        assert_eq!(rows(&g), [vec!["main"], vec!["Explore"], vec!["Plan"]]);
        assert_eq!(g.title, "proj");
        assert_eq!(g.state(), State::Done);
    }

    #[test]
    fn overlapping_siblings_share_a_row() {
        let g = Script::new()
            .spawn("e", "Explore")
            .done(Some("e"))
            .spawn("a1", "api")
            .spawn("a2", "ui")
            .done(Some("a2"))
            .graph();
        assert_eq!(rows(&g), [vec!["main"], vec!["Explore"], vec!["api", "ui"]]);
        assert_eq!(g.nodes[MAIN].state(), State::Running);
    }

    #[test]
    fn repeating_the_same_agent_adds_visits() {
        let mut s = Script::new();
        for (i, ok) in [false, false, true].into_iter().enumerate() {
            let id = format!("w{i}");
            s.spawn(&id, "worker")
                .tool(Some(&id), &format!("c{i}"), Some(ok))
                .done(Some(&id));
        }
        let g = s.graph();
        assert_eq!(rows(&g), [vec!["main"], vec!["worker"]]);
        let states: Vec<State> = g.nodes[1].visits.iter().map(|v| v.state).collect();
        assert_eq!(states, [State::Failed, State::Failed, State::Done]);
    }

    #[test]
    fn alternating_agents_form_a_loop() {
        let mut s = Script::new();
        for i in 0..3 {
            s.spawn(&format!("i{i}"), "implement").done(Some(&format!("i{i}")));
            s.spawn(&format!("r{i}"), "review").done(Some(&format!("r{i}")));
        }
        let g = s.graph();
        assert_eq!(rows(&g), [vec!["main"], vec!["↻implement+review"]]);
        assert_eq!(crate::graph::loop_count(&g, &[1, 2]), 3);
    }

    #[test]
    fn repeating_a_parallel_group_counts_visits_without_a_loop() {
        let mut s = Script::new();
        for i in 0..3 {
            let (a, b) = (format!("a{i}"), format!("b{i}"));
            s.spawn(&a, "api").spawn(&b, "ui").done(Some(&a)).done(Some(&b));
        }
        let g = s.graph();
        assert_eq!(rows(&g), [vec!["main"], vec!["api", "ui"]]);
        assert_eq!((g.nodes[1].visits.len(), g.nodes[2].visits.len()), (3, 3));
    }

    #[test]
    fn parallel_instances_of_the_same_type_get_their_own_boxes() {
        let g = Script::new().spawn("a", "worker").spawn("b", "worker").graph();
        assert_eq!(rows(&g), [vec!["main"], vec!["worker", "worker#2"]]);
    }

    #[test]
    fn nested_spawns_attach_to_their_parent() {
        let mut s = Script::new();
        s.spawn("a1", "lead");
        s.at(Event::AgentSpawn {
            agent: Some("b1".into()),
            parent: Some("a1".into()),
            agent_type: "helper".into(),
            description: String::new(),
            model: None,
        });
        let g = s.graph();
        assert_eq!(rows(&g), [vec!["main"], vec!["lead"], vec!["helper"]]);
    }

    #[test]
    fn session_end_settles_everything_and_unknown_agents_are_ignored() {
        let g = Script::new()
            .spawn("a1", "Explore")
            .tool(Some("a1"), "t", None)
            .tool(Some("ghost"), "g", Some(false))
            .at(Event::SessionEnd)
            .graph();
        assert!(g.ended);
        assert_eq!(g.state(), State::Done);
        assert_eq!(g.nodes[1].current().unwrap().tools[0].state, State::Done);
    }
}
