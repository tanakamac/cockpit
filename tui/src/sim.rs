// SPDX-License-Identifier: AGPL-3.0-only

//! シミュレーション：プレイブックの手順の上で「現在地」を手で1手ずつ進める。
//!
//! 手順を状態、`next` を遷移とみなした状態機械を、実行せずに辿る。分岐では候補に番号を振り、
//! 選んだ方へ進む。戻る（取り消し）もできる。同じ手順に何度も来れば周回として数える。

use crate::defs::DONE;
use crate::graph::{Graph, State, Visit};

/// 次に進める先。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Step(usize),
    /// `done`：プレイブックの終わり。
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SimState {
    /// 通った手順の列（最後が現在地）。空なら開始前。
    pub path: Vec<usize>,
    pub finished: bool,
}

impl SimState {
    pub fn current(&self) -> Option<usize> {
        self.path.last().copied()
    }

    /// いま選べる先。開始前なら最初の手順。
    pub fn candidates(&self, g: &Graph) -> Vec<Target> {
        // 手順の流れがないグラフ（手順のないスキル、エージェント一覧）は辿れない。
        if self.finished || g.nodes.iter().all(|n| n.next.is_empty()) {
            return Vec::new();
        }
        let Some(cur) = self.current() else {
            return vec![Target::Step(0)];
        };
        g.nodes[cur]
            .next
            .iter()
            .filter_map(|n| {
                if n == DONE {
                    Some(Target::Done)
                } else {
                    g.find(n).map(Target::Step)
                }
            })
            .collect()
    }

    /// `k` 番目（0始まり）の候補へ進む。進めなければ false。
    pub fn advance(&mut self, g: &Graph, k: usize) -> bool {
        match self.candidates(g).get(k) {
            Some(Target::Step(i)) => {
                self.path.push(*i);
                true
            }
            Some(Target::Done) => {
                self.finished = true;
                true
            }
            None => false,
        }
    }

    /// 1手戻す。
    pub fn undo(&mut self) -> bool {
        if self.finished {
            self.finished = false;
            return true;
        }
        self.path.pop().is_some()
    }

    pub fn reset(&mut self) {
        *self = SimState::default();
    }

    /// 現在地と通った道を、グラフの動いた記録（visits）として書き込んだ写しを返す。
    /// 現在地は「実行中」、通った手順は「完了」として描かれる。
    pub fn apply(&self, g: &Graph) -> Graph {
        let mut out = g.clone();
        for n in &mut out.nodes {
            n.visits.clear();
        }
        for (step, &i) in self.path.iter().enumerate() {
            let mut v = Visit::start(None, step as u64);
            let is_current = step + 1 == self.path.len() && !self.finished;
            if !is_current {
                v.state = State::Done;
                v.ended_ms = Some(step as u64);
            }
            out.nodes[i].visits.push(v);
        }
        for (k, t) in self.candidates(g).iter().enumerate() {
            if let Target::Step(i) = t {
                out.nodes[*i].badge = Some(format!("[{}]", k + 1));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defs::{Defs, Role, SkillDef, StepDef};
    use crate::graph::from_skill;
    use std::path::PathBuf;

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
    fn walks_a_loop_and_finishes() {
        let g = playbook();
        let mut s = SimState::default();
        assert_eq!(s.candidates(&g), [Target::Step(0)]);
        assert!(s.advance(&g, 0)); // implement
        assert!(s.advance(&g, 0)); // review
        assert_eq!(s.candidates(&g), [Target::Step(0), Target::Done]);
        assert!(s.advance(&g, 0)); // implement（2周目）
        assert!(s.advance(&g, 0)); // review
        assert!(!s.advance(&g, 5));
        assert!(s.advance(&g, 1)); // done
        assert!(s.finished);
        assert!(s.candidates(&g).is_empty());

        let shown = s.apply(&g);
        assert_eq!(shown.nodes[0].visits.len(), 2);
        assert_eq!(shown.nodes[1].visits.len(), 2);
        assert_eq!(shown.state(), State::Done);
    }

    #[test]
    fn marks_the_current_step_and_candidates() {
        let g = playbook();
        let mut s = SimState::default();
        assert_eq!(s.apply(&g).nodes[0].badge.as_deref(), Some("[1]"));
        s.advance(&g, 0);
        s.advance(&g, 0);
        let shown = s.apply(&g);
        assert_eq!(
            shown.nodes[1].state(),
            State::Running,
            "the current step is shown as running"
        );
        assert_eq!(shown.nodes[0].state(), State::Done);
        assert_eq!(shown.nodes[0].badge.as_deref(), Some("[1]"));
        assert!(
            g.nodes.iter().all(|n| n.badge.is_none()),
            "the definition itself is untouched"
        );
    }

    #[test]
    fn graphs_without_a_flow_have_no_candidates() {
        let mut g = playbook();
        for n in &mut g.nodes {
            n.next.clear();
        }
        let s = SimState::default();
        assert!(s.candidates(&g).is_empty());
        assert!(s.apply(&g).nodes.iter().all(|n| n.badge.is_none()));
    }

    #[test]
    fn undo_and_reset() {
        let g = playbook();
        let mut s = SimState::default();
        s.advance(&g, 0);
        s.advance(&g, 0);
        s.advance(&g, 1);
        assert!(s.undo());
        assert!(!s.finished && s.current() == Some(1));
        assert!(s.undo() && s.undo());
        assert!(!s.undo());
        s.advance(&g, 0);
        s.reset();
        assert_eq!(s, SimState::default());
    }
}
