// SPDX-License-Identifier: AGPL-3.0-only

//! 画面の状態とキー操作。入出力を持たない純粋な状態遷移なので、そのままテストできる。

use crate::model::SessionGraph;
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
    Char(char),
    CtrlC,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Mode {
    /// グラフを見て回る。
    #[default]
    Normal,
    /// 選択中のセッションへ送る文を入力中。
    Input(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    None,
    Send { session: String, text: String },
    Quit,
}

#[derive(Debug, Default)]
pub struct App {
    pub graphs: Vec<SessionGraph>,
    active: Option<String>,
    /// セッションごとの選択ノード（`SessionGraph::order` の中の位置）。
    selected: HashMap<String, usize>,
    /// 手で縮めたセッション。
    pub collapsed: HashSet<String>,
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

    pub fn set_graphs(&mut self, graphs: Vec<SessionGraph>) {
        self.graphs = graphs;
        // 選択中のセッションがなければ、最初のものを選ぶ。
        if self.active_index().is_none() {
            self.active = self.graphs.first().map(|g| g.id.clone());
        }
    }

    pub fn active_index(&self) -> Option<usize> {
        let id = self.active.as_ref()?;
        self.graphs.iter().position(|g| &g.id == id)
    }

    pub fn active_graph(&self) -> Option<&SessionGraph> {
        self.active_index().map(|i| &self.graphs[i])
    }

    /// 選択中セッションで選ばれているノード番号。
    pub fn selected_node(&self, g: &SessionGraph) -> usize {
        let order = g.order();
        let pos = self
            .selected
            .get(&g.id)
            .copied()
            .unwrap_or(0)
            .min(order.len().saturating_sub(1));
        order.get(pos).copied().unwrap_or(0)
    }

    fn move_session(&mut self, delta: isize) {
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
        let Some(g) = self.active_graph() else { return };
        let len = g.order().len();
        let id = g.id.clone();
        let cur = self.selected.get(&id).copied().unwrap_or(0) as isize;
        let next = (cur + delta).clamp(0, len.saturating_sub(1) as isize) as usize;
        self.selected.insert(id, next);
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

    pub fn handle(&mut self, key: Key) -> Action {
        self.notice = None;
        if key == Key::CtrlC {
            return Action::Quit;
        }
        match &mut self.mode {
            Mode::Input(buf) => match key {
                Key::Esc => self.mode = Mode::Normal,
                Key::Backspace => {
                    buf.pop();
                }
                Key::Char(c) => buf.push(c),
                Key::Enter => {
                    let text = buf.trim().to_owned();
                    self.mode = Mode::Normal;
                    if let (false, Some(g)) = (text.is_empty(), self.active_graph()) {
                        let session = g.id.clone();
                        self.sent.entry(session.clone()).or_default().push(text.clone());
                        return Action::Send { session, text };
                    }
                }
                _ => {}
            },
            Mode::Normal => match key {
                Key::Left => self.move_session(-1),
                Key::Right => self.move_session(1),
                Key::Up => self.move_node(-1),
                Key::Down => self.move_node(1),
                Key::Enter => {
                    if self.active_graph().is_some() {
                        self.mode = Mode::Input(String::new());
                    } else {
                        self.notice = Some("送信先のセッションがありません".into());
                    }
                }
                Key::Char('c') => self.toggle_collapse_others(),
                Key::Char('q') => return Action::Quit,
                _ => {}
            },
        }
        Action::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Event;
    use crate::hub::Stamped;
    use crate::model::build;

    fn graph(id: &str, spawns: &[&str]) -> SessionGraph {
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
    fn c_toggles_collapsing_the_other_sessions() {
        let mut a = app();
        a.handle(Key::Char('c'));
        assert!(a.collapsed.contains("s2") && !a.collapsed.contains("s1"));
        a.handle(Key::Char('c'));
        assert!(a.collapsed.is_empty());
        a.handle(Key::Char('c'));
        a.handle(Key::Right); // 縮んだセッションへ移ると開く
        assert!(!a.collapsed.contains("s2"));
    }

    #[test]
    fn quitting_and_no_sessions() {
        let mut a = App::new("/tmp/x.sock");
        assert_eq!(a.handle(Key::Enter), Action::None);
        assert!(a.notice.is_some());
        assert_eq!(a.handle(Key::Char('q')), Action::Quit);
        assert_eq!(a.handle(Key::CtrlC), Action::Quit);
    }
}
