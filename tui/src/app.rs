// SPDX-License-Identifier: AGPL-3.0-only

//! 画面の状態とキー操作。入出力を持たない純粋な状態遷移なので、そのままテストできる。
//!
//! 表示は2つ：
//! - LIVE：実行中のセッション。選択中のセッションへ文を送れる
//! - SIM：スキル（プレイブック）とエージェントの定義。手順の上で現在地を手で進める

use crate::graph::Graph;
use crate::sim::SimState;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    Enter,
    Esc,
    Backspace,
    Tab,
    Char(char),
    CtrlC,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum View {
    #[default]
    Live,
    Sim,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Mode {
    /// グラフを見て回る。
    #[default]
    Normal,
    /// 選択中のセッションへ送る文を入力中（LIVE のみ）。
    Input(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    None,
    Send { session: String, text: String },
    Quit,
}

/// 横に並ぶレーンの集まり（LIVE と SIM にそれぞれ1つ）。
#[derive(Debug, Default)]
pub struct Lanes {
    pub graphs: Vec<Graph>,
    active: Option<String>,
    /// レーンごとの選択ノード（`Graph::order` の中の位置）。
    selected: HashMap<String, usize>,
    /// 手で縮めたレーン。
    pub collapsed: HashSet<String>,
}

impl Lanes {
    pub fn set(&mut self, graphs: Vec<Graph>) {
        self.graphs = graphs;
        if self.active_index().is_none() {
            self.active = self.graphs.first().map(|g| g.id.clone());
        }
    }

    pub fn active_index(&self) -> Option<usize> {
        let id = self.active.as_ref()?;
        self.graphs.iter().position(|g| &g.id == id)
    }

    pub fn active(&self) -> Option<&Graph> {
        self.active_index().map(|i| &self.graphs[i])
    }

    pub fn selected_node(&self, g: &Graph) -> usize {
        let order = g.order();
        let pos = self
            .selected
            .get(&g.id)
            .copied()
            .unwrap_or(0)
            .min(order.len().saturating_sub(1));
        order.get(pos).copied().unwrap_or(0)
    }

    fn move_lane(&mut self, delta: isize) {
        let n = self.graphs.len();
        if n == 0 {
            return;
        }
        let cur = self.active_index().unwrap_or(0) as isize;
        let next = (cur + delta).rem_euclid(n as isize) as usize;
        let id = self.graphs[next].id.clone();
        self.collapsed.remove(&id);
        self.active = Some(id);
    }

    fn move_node(&mut self, delta: isize) {
        let Some(g) = self.active() else { return };
        let len = g.order().len();
        let id = g.id.clone();
        let cur = self.selected.get(&id).copied().unwrap_or(0) as isize;
        let next = (cur + delta).clamp(0, len.saturating_sub(1) as isize) as usize;
        self.selected.insert(id, next);
    }

    /// ノード番号 `node` を選ぶ。
    fn select(&mut self, node: usize) {
        let Some(g) = self.active() else { return };
        if let Some(pos) = g.order().iter().position(|&i| i == node) {
            let id = g.id.clone();
            self.selected.insert(id, pos);
        }
    }

    fn toggle_collapse_others(&mut self) {
        let active = self.active.clone();
        let others: Vec<String> = self
            .graphs
            .iter()
            .map(|g| g.id.clone())
            .filter(|id| Some(id) != active.as_ref())
            .collect();
        if others.iter().any(|id| !self.collapsed.contains(id)) {
            self.collapsed.extend(others);
        } else {
            self.collapsed.clear();
        }
    }
}

#[derive(Debug, Default)]
pub struct App {
    pub view: View,
    pub live: Lanes,
    /// SIM のレーン（定義そのもの。現在地は `sims` に別に持つ）。
    pub sim: Lanes,
    pub sims: HashMap<String, SimState>,
    pub mode: Mode,
    /// セッションごとに送った文。
    pub sent: HashMap<String, Vec<String>>,
    pub notice: Option<String>,
    pub socket: String,
}

impl App {
    pub fn new(socket: &str) -> App {
        App {
            socket: socket.to_owned(),
            ..App::default()
        }
    }

    pub fn set_graphs(&mut self, graphs: Vec<Graph>) {
        self.live.set(graphs);
    }

    pub fn set_definitions(&mut self, graphs: Vec<Graph>) {
        self.sim.set(graphs);
    }

    pub fn lanes(&self) -> &Lanes {
        match self.view {
            View::Live => &self.live,
            View::Sim => &self.sim,
        }
    }

    fn lanes_mut(&mut self) -> &mut Lanes {
        match self.view {
            View::Live => &mut self.live,
            View::Sim => &mut self.sim,
        }
    }

    /// 画面に出すグラフ。SIM では現在地を書き込んだ写し。
    pub fn shown(&self) -> Vec<Graph> {
        match self.view {
            View::Live => self.live.graphs.clone(),
            View::Sim => self
                .sim
                .graphs
                .iter()
                .map(|g| self.sims.get(&g.id).cloned().unwrap_or_default().apply(g))
                .collect(),
        }
    }

    pub fn active_index(&self) -> Option<usize> {
        self.lanes().active_index()
    }

    pub fn active_graph(&self) -> Option<&Graph> {
        self.lanes().active()
    }

    pub fn selected_node(&self, g: &Graph) -> usize {
        self.lanes().selected_node(g)
    }

    pub fn sim_state(&self) -> Option<&SimState> {
        self.sim.active().and_then(|g| self.sims.get(&g.id))
    }

    /// SIM：k 番目の候補へ進み、進んだ先を選択する。
    fn sim_step(&mut self, k: usize) {
        let Some(g) = self.sim.active().cloned() else { return };
        let state = self.sims.entry(g.id.clone()).or_default();
        if state.advance(&g, k) {
            if let Some(cur) = state.current() {
                self.sim.select(cur);
            }
        } else {
            self.notice = Some(if state.finished {
                "最後まで進みました（⌫ で戻る、r で最初から）".into()
            } else {
                "その番号の候補はありません".into()
            });
        }
    }

    fn sim_undo(&mut self) {
        let Some(id) = self.sim.active().map(|g| g.id.clone()) else {
            return;
        };
        let state = self.sims.entry(id).or_default();
        if state.undo()
            && let Some(cur) = state.current()
        {
            self.sim.select(cur);
        }
    }

    pub fn handle(&mut self, key: Key) -> Action {
        self.notice = None;
        if key == Key::CtrlC {
            return Action::Quit;
        }
        if let Mode::Input(buf) = &mut self.mode {
            match key {
                Key::Esc => self.mode = Mode::Normal,
                Key::Backspace => {
                    buf.pop();
                }
                Key::Char(c) => buf.push(c),
                Key::Enter => {
                    let text = buf.trim().to_owned();
                    self.mode = Mode::Normal;
                    if let (false, Some(g)) = (text.is_empty(), self.live.active()) {
                        let session = g.id.clone();
                        self.sent.entry(session.clone()).or_default().push(text.clone());
                        return Action::Send { session, text };
                    }
                }
                _ => {}
            }
            return Action::None;
        }
        match key {
            Key::Tab => self.view = if self.view == View::Live { View::Sim } else { View::Live },
            Key::Left => self.lanes_mut().move_lane(-1),
            Key::Right => self.lanes_mut().move_lane(1),
            Key::Up => self.lanes_mut().move_node(-1),
            Key::Down => self.lanes_mut().move_node(1),
            Key::Char('c') => self.lanes_mut().toggle_collapse_others(),
            Key::Char('q') => return Action::Quit,
            _ => match self.view {
                View::Live => match key {
                    Key::Enter if self.live.active().is_some() => self.mode = Mode::Input(String::new()),
                    Key::Enter => self.notice = Some("送信先のセッションがありません".into()),
                    _ => {}
                },
                View::Sim => match key {
                    Key::Enter => self.sim_step(0),
                    Key::Char(c @ '1'..='9') => self.sim_step(c as usize - '1' as usize),
                    Key::Backspace => self.sim_undo(),
                    Key::Char('r') => {
                        if let Some(id) = self.sim.active().map(|g| g.id.clone()) {
                            self.sims.remove(&id);
                        }
                    }
                    _ => {}
                },
            },
        }
        Action::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defs::{Defs, Role, SkillDef, StepDef};
    use crate::event::Event;
    use crate::graph::{State, from_skill};
    use crate::hub::Stamped;
    use crate::live::build;
    use std::path::PathBuf;

    fn graph(id: &str, spawns: &[&str]) -> Graph {
        let events: Vec<Stamped> = spawns
            .iter()
            .enumerate()
            .map(|(i, ty)| Stamped {
                at_ms: i as u64,
                event: Event::AgentSpawn {
                    agent: Some(format!("{id}-{i}")),
                    parent: None,
                    agent_type: ty.to_string(),
                    description: String::new(),
                    model: None,
                },
            })
            .collect();
        build(id, "/w", &events)
    }

    fn app() -> App {
        let mut a = App::new("/tmp/x.sock");
        a.set_graphs(vec![graph("s1", &["a", "b"]), graph("s2", &[])]);
        a
    }

    fn playbook() -> Graph {
        let step = |id: &str, next: &[&str]| StepDef {
            id: id.into(),
            by: Role::Main,
            does: String::new(),
            next: next.iter().map(|s| s.to_string()).collect(),
            model: None,
        };
        let skill = SkillDef {
            name: "ship".into(),
            description: String::new(),
            path: PathBuf::new(),
            steps: Some(vec![
                step("implement", &["review"]),
                step("review", &["implement", "done"]),
            ]),
            warnings: vec![],
        };
        from_skill(&skill, &Defs::default())
    }

    #[test]
    fn arrows_move_between_sessions_and_nodes() {
        let mut a = app();
        assert_eq!(a.active_index(), Some(0));
        a.handle(Key::Down);
        a.handle(Key::Down);
        a.handle(Key::Down); // 端で止まる
        let g = a.active_graph().unwrap().clone();
        assert_eq!(a.selected_node(&g), 2);
        a.handle(Key::Right);
        assert_eq!(a.active_index(), Some(1));
        a.handle(Key::Right); // 端から先頭へ回る
        assert_eq!(a.active_index(), Some(0));
        a.handle(Key::Left);
        assert_eq!(a.active_index(), Some(1));
    }

    #[test]
    fn active_session_survives_reordering_updates() {
        let mut a = app();
        a.handle(Key::Right);
        a.set_graphs(vec![graph("s0", &[]), graph("s1", &["a"]), graph("s2", &[])]);
        assert_eq!(a.active_graph().unwrap().id, "s2");
    }

    #[test]
    fn enter_types_a_message_and_sends_it() {
        let mut a = app();
        assert_eq!(a.handle(Key::Enter), Action::None);
        for c in "hi!".chars() {
            a.handle(Key::Char(c));
        }
        a.handle(Key::Backspace);
        assert_eq!(a.mode, Mode::Input("hi".into()));
        assert_eq!(a.handle(Key::Char('q')), Action::None, "q is text while typing");
        assert_eq!(a.handle(Key::Tab), Action::None);
        assert_eq!(a.view, View::Live, "Tab is ignored while typing");
        assert_eq!(
            a.handle(Key::Enter),
            Action::Send {
                session: "s1".into(),
                text: "hiq".into()
            }
        );
        assert_eq!(a.mode, Mode::Normal);
        assert_eq!(a.sent["s1"], ["hiq"]);
    }

    #[test]
    fn esc_and_empty_input_send_nothing() {
        let mut a = app();
        a.handle(Key::Enter);
        a.handle(Key::Char('x'));
        a.handle(Key::Esc);
        assert_eq!(a.mode, Mode::Normal);
        a.handle(Key::Enter);
        a.handle(Key::Char(' '));
        assert_eq!(a.handle(Key::Enter), Action::None);
        assert!(a.sent.is_empty());
    }

    #[test]
    fn c_toggles_collapsing_the_other_lanes() {
        let mut a = app();
        a.handle(Key::Char('c'));
        assert!(a.live.collapsed.contains("s2") && !a.live.collapsed.contains("s1"));
        a.handle(Key::Char('c'));
        assert!(a.live.collapsed.is_empty());
        a.handle(Key::Char('c'));
        a.handle(Key::Right); // 縮んだレーンへ移ると開く
        assert!(!a.live.collapsed.contains("s2"));
    }

    #[test]
    fn quitting_and_no_sessions() {
        let mut a = App::new("/tmp/x.sock");
        assert_eq!(a.handle(Key::Enter), Action::None);
        assert!(a.notice.is_some());
        assert_eq!(a.handle(Key::Char('q')), Action::Quit);
        assert_eq!(a.handle(Key::CtrlC), Action::Quit);
    }

    #[test]
    fn tab_switches_views_and_each_keeps_its_own_lanes() {
        let mut a = app();
        a.set_definitions(vec![playbook()]);
        a.handle(Key::Right);
        a.handle(Key::Tab);
        assert_eq!(a.view, View::Sim);
        assert_eq!(a.active_graph().unwrap().id, "skill:ship");
        a.handle(Key::Tab);
        assert_eq!(a.active_graph().unwrap().id, "s2", "LIVE selection is kept");
    }

    #[test]
    fn sim_keys_walk_the_playbook() {
        let mut a = app();
        a.set_definitions(vec![playbook()]);
        a.handle(Key::Tab);
        a.handle(Key::Enter); // 開始：implement
        a.handle(Key::Enter); // review
        let shown = &a.shown()[0];
        assert_eq!(shown.nodes[1].state(), State::Running);
        assert_eq!(
            a.selected_node(&a.sim.graphs[0]),
            1,
            "selection follows the current step"
        );
        a.handle(Key::Char('9'));
        assert!(a.notice.is_some());
        a.handle(Key::Char('2')); // done
        assert!(a.sim_state().unwrap().finished);
        a.handle(Key::Enter);
        assert!(a.notice.as_deref().unwrap_or("").contains("最後まで"));
        a.handle(Key::Backspace);
        assert!(!a.sim_state().unwrap().finished);
        a.handle(Key::Char('r'));
        assert!(a.sim_state().is_none());
        assert_eq!(a.mode, Mode::Normal, "Enter never opens the input box in SIM");
    }
}
