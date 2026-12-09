// SPDX-License-Identifier: AGPL-3.0-only

//! 作業グラフ。実行中のセッションも、スキル（プレイブック）の定義も、この1つの形で表す。
//!
//! - ノード：手順、またはエージェントなどの役割。「誰が（role）」「何をするか（does）」を持つ
//! - 線：定義上の次（Planned）、起動（Spawn）、時間の前後（Then）、引き継ぎ（Handoff）、返答（Reply）
//! - 配置：返答以外の線で強連結成分を求め、互いに行き来できるノードの集まりを1つのループとして畳む。
//!   畳んだあとのグラフは閉路がないので、上から下へ段に並べられる。

use crate::defs::{DONE, Defs, Role, SkillDef};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// まだ一度も動いていない。
    Idle,
    Running,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tool {
    pub name: String,
    pub call_id: String,
    pub state: State,
}

/// ノードが1回動いた記録（実行中の1周、シミュレーションの1手）。
#[derive(Debug, Clone, PartialEq)]
pub struct Visit {
    pub agent_id: Option<String>,
    pub state: State,
    pub started_ms: u64,
    pub ended_ms: Option<u64>,
    pub tools: Vec<Tool>,
}

impl Visit {
    pub fn start(agent_id: Option<String>, at: u64) -> Visit {
        Visit {
            agent_id,
            state: State::Running,
            started_ms: at,
            ended_ms: None,
            tools: Vec::new(),
        }
    }

    /// 終わらせる。最後に終わったツールが NG なら NG。
    pub fn finish(&mut self, at: u64) {
        let last = self.tools.iter().rev().find(|t| t.state != State::Running);
        self.state = if matches!(last, Some(t) if t.state == State::Failed) {
            State::Failed
        } else {
            State::Done
        };
        self.ended_ms = Some(at);
        for t in &mut self.tools {
            if t.state == State::Running {
                t.state = State::Done;
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// グラフの中で一意な名前（手順の id、エージェント名など）。
    pub key: String,
    pub title: String,
    pub role: Role,
    pub does: String,
    pub model: Option<String>,
    /// 定義上の次の手順（`done` を含みうる）。
    pub next: Vec<String>,
    /// 定義に書かれたものか（実行中に初めて現れたものは false）。
    pub defined: bool,
    pub visits: Vec<Visit>,
    /// 補足の1行（エージェントの使えるツールなど）。
    pub info: String,
    /// 名前の横に出す小さな印（シミュレーションの候補番号など）。
    pub badge: Option<String>,
    /// 注意書き（定義の問題、定義からの逸脱など）。
    pub notes: Vec<String>,
}

impl Node {
    pub fn new(key: &str, title: &str, role: Role) -> Node {
        Node {
            key: key.to_owned(),
            title: title.to_owned(),
            role,
            does: String::new(),
            model: None,
            next: Vec::new(),
            defined: false,
            visits: Vec::new(),
            info: String::new(),
            badge: None,
            notes: Vec::new(),
        }
    }

    pub fn state(&self) -> State {
        self.visits.last().map_or(State::Idle, |v| v.state)
    }

    pub fn current(&self) -> Option<&Visit> {
        self.visits.last()
    }

    pub fn current_mut(&mut self) -> Option<&mut Visit> {
        self.visits.last_mut()
    }

    pub fn is_main(&self) -> bool {
        self.role == Role::Main
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EdgeKind {
    Planned,
    Spawn,
    Then,
    Handoff,
    Reply,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
    pub kind: EdgeKind,
    pub count: u32,
    /// 定義にない動き。
    pub deviation: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Graph {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub ended: bool,
    pub started_ms: u64,
    /// グラフ全体への注意書き（定義の警告など）。
    pub warnings: Vec<String>,
}

impl Graph {
    pub fn new(id: &str, title: &str) -> Graph {
        Graph {
            id: id.to_owned(),
            title: title.to_owned(),
            ..Graph::default()
        }
    }

    pub fn add(&mut self, node: Node) -> usize {
        self.nodes.push(node);
        self.nodes.len() - 1
    }

    pub fn find(&self, key: &str) -> Option<usize> {
        self.nodes.iter().position(|n| n.key == key)
    }

    /// 線を足す（同じ向き・種類の線があれば回数を増やす）。
    pub fn link(&mut self, from: usize, to: usize, kind: EdgeKind) -> &mut Edge {
        let i = match self
            .edges
            .iter()
            .position(|e| e.from == from && e.to == to && e.kind == kind)
        {
            Some(i) => {
                self.edges[i].count += 1;
                i
            }
            None => {
                self.edges.push(Edge {
                    from,
                    to,
                    kind,
                    count: 1,
                    deviation: false,
                });
                self.edges.len() - 1
            }
        };
        &mut self.edges[i]
    }

    pub fn state(&self) -> State {
        let states: Vec<State> = self.nodes.iter().map(Node::state).collect();
        if states.contains(&State::Running) {
            State::Running
        } else if states.contains(&State::Failed) {
            State::Failed
        } else if states.contains(&State::Done) {
            State::Done
        } else {
            State::Idle
        }
    }

    /// 上から下、左から右の順のノード番号。キーボードでの移動順。
    pub fn order(&self) -> Vec<usize> {
        layout(self)
            .into_iter()
            .flatten()
            .flat_map(|b| match b {
                Block::One(i) => vec![i],
                Block::Loop(m) => m,
            })
            .collect()
    }

    /// ノード `i` の外向きの線（返答以外）。
    pub fn outgoing(&self, i: usize) -> impl Iterator<Item = &Edge> {
        self.edges
            .iter()
            .filter(move |e| e.from == i && e.kind != EdgeKind::Reply)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    One(usize),
    /// 互いに行き来できるノードの集まり（ループ）。並びは元のノード順。
    Loop(Vec<usize>),
}

/// 配置に使う線（返答は「戻る」動きなので、段の決定とループの判定には使わない）。
fn structural(g: &Graph) -> Vec<(usize, usize)> {
    g.edges
        .iter()
        .filter(|e| e.kind != EdgeKind::Reply)
        .map(|e| (e.from, e.to))
        .collect()
}

/// 強連結成分。各ノードの成分番号を返す（Tarjan のアルゴリズム、再帰なし）。
pub fn components(n: usize, edges: &[(usize, usize)]) -> Vec<usize> {
    let mut adj = vec![Vec::new(); n];
    for &(a, b) in edges {
        adj[a].push(b);
    }
    let (mut index, mut low, mut on_stack) = (vec![usize::MAX; n], vec![0; n], vec![false; n]);
    let (mut stack, mut comp, mut next_index, mut next_comp) = (Vec::new(), vec![usize::MAX; n], 0, 0);
    for root in 0..n {
        if index[root] != usize::MAX {
            continue;
        }
        // (ノード, 次に見る隣接の位置)
        let mut call = vec![(root, 0usize)];
        while let Some(&mut (v, ref mut pos)) = call.last_mut() {
            if *pos == 0 && index[v] == usize::MAX {
                index[v] = next_index;
                low[v] = next_index;
                next_index += 1;
                stack.push(v);
                on_stack[v] = true;
            }
            if let Some(&w) = adj[v].get(*pos) {
                *pos += 1;
                if index[w] == usize::MAX {
                    call.push((w, 0));
                } else if on_stack[w] {
                    low[v] = low[v].min(index[w]);
                }
                continue;
            }
            call.pop();
            if let Some(&(parent, _)) = call.last() {
                low[parent] = low[parent].min(low[v]);
            }
            if low[v] == index[v] {
                while let Some(w) = stack.pop() {
                    on_stack[w] = false;
                    comp[w] = next_comp;
                    if w == v {
                        break;
                    }
                }
                next_comp += 1;
            }
        }
    }
    comp
}

/// 段に並べる。ループは1つのかたまりにし、どの線にもつながらないノードは最後に1つずつ並べる。
pub fn layout(g: &Graph) -> Vec<Vec<Block>> {
    let n = g.nodes.len();
    if n == 0 {
        return Vec::new();
    }
    let edges = structural(g);
    let comp = components(n, &edges);
    let ncomp = comp.iter().max().map_or(0, |m| m + 1);
    let mut members: Vec<Vec<usize>> = vec![Vec::new(); ncomp];
    for (i, &c) in comp.iter().enumerate() {
        members[c].push(i);
    }
    let self_loop: Vec<bool> = (0..ncomp)
        .map(|c| edges.iter().any(|&(a, b)| a == b && comp[a] == c))
        .collect();
    let mut succ: Vec<Vec<usize>> = vec![Vec::new(); ncomp];
    let mut indeg = vec![0usize; ncomp];
    let mut touched = vec![false; ncomp];
    for &(a, b) in &edges {
        touched[comp[a]] = true;
        touched[comp[b]] = true;
        let (ca, cb) = (comp[a], comp[b]);
        if ca != cb && !succ[ca].contains(&cb) {
            succ[ca].push(cb);
            indeg[cb] += 1;
        }
    }
    // 最長経路で段を決める（Kahn の方法）。
    let mut layer = vec![0usize; ncomp];
    let mut queue: Vec<usize> = (0..ncomp).filter(|&c| indeg[c] == 0 && touched[c]).collect();
    queue.sort_by_key(|&c| members[c][0]);
    let mut qi = 0;
    while qi < queue.len() {
        let c = queue[qi];
        qi += 1;
        for &d in &succ[c] {
            layer[d] = layer[d].max(layer[c] + 1);
            indeg[d] -= 1;
            if indeg[d] == 0 {
                queue.push(d);
            }
        }
    }
    let deepest = (0..ncomp).filter(|&c| touched[c]).map(|c| layer[c]).max();
    let mut extra = deepest.map_or(0, |d| d + 1);
    let mut comps: Vec<usize> = (0..ncomp).collect();
    comps.sort_by_key(|&c| members[c][0]);
    for &c in &comps {
        if !touched[c] {
            layer[c] = extra;
            extra += 1;
        }
    }
    let rows_n = layer.iter().max().map_or(0, |m| m + 1);
    let mut rows: Vec<Vec<Block>> = vec![Vec::new(); rows_n];
    for c in comps {
        let block = if members[c].len() > 1 || self_loop[c] {
            Block::Loop(members[c].clone())
        } else {
            Block::One(members[c][0])
        };
        rows[layer[c]].push(block);
    }
    rows.retain(|r| !r.is_empty());
    rows
}

/// ループの周回数：メンバーのうち最も多く動いた回数。
pub fn loop_count(g: &Graph, members: &[usize]) -> usize {
    members.iter().map(|&i| g.nodes[i].visits.len()).max().unwrap_or(0)
}

/// ループの中で「戻る」線（並びで後ろのメンバーから前のメンバーへ）。
pub fn back_edges(g: &Graph, members: &[usize]) -> Vec<(usize, usize)> {
    let pos: HashMap<usize, usize> = members.iter().enumerate().map(|(p, &i)| (i, p)).collect();
    let mut out: Vec<(usize, usize)> = g
        .edges
        .iter()
        .filter(|e| e.kind != EdgeKind::Reply)
        .filter_map(|e| match (pos.get(&e.from), pos.get(&e.to)) {
            (Some(&a), Some(&b)) if a >= b => Some((e.from, e.to)),
            _ => None,
        })
        .collect();
    out.dedup();
    out
}

fn model_for(role: &Role, step_model: &Option<String>, defs: &Defs) -> Option<String> {
    step_model.clone().or_else(|| match role {
        Role::Agent(name) => defs.agent(name).and_then(|a| a.model.clone()),
        _ => None,
    })
}

/// スキル1つをグラフにする。手順があればプレイブック、なければスキルの説明だけの1ノード。
pub fn from_skill(skill: &SkillDef, defs: &Defs) -> Graph {
    let mut g = Graph::new(&format!("skill:{}", skill.name), &skill.name);
    g.subtitle = skill.path.display().to_string();
    g.warnings = skill.warnings.clone();
    let Some(steps) = &skill.steps else {
        let mut n = Node::new(&skill.name, &skill.name, Role::Other("スキル".into()));
        n.does = skill.description.clone();
        n.defined = true;
        n.info = "cockpit.steps を書くと手順を表示できます".into();
        g.add(n);
        return g;
    };
    for s in steps {
        let mut n = Node::new(&s.id, &s.id, s.by.clone());
        n.does = s.does.clone();
        n.model = model_for(&s.by, &s.model, defs);
        n.next = s.next.clone();
        n.defined = true;
        if let Role::Agent(name) = &s.by
            && defs.agent(name).is_none()
        {
            n.notes.push(format!("エージェント `{name}` の定義が見つかりません"));
        }
        g.add(n);
    }
    for (i, s) in steps.iter().enumerate() {
        for next in s.next.iter().filter(|n| n.as_str() != DONE) {
            if let Some(j) = g.find(next) {
                g.link(i, j, EdgeKind::Planned);
            }
        }
    }
    g
}

/// エージェント定義の一覧。線はなく、1段に1つずつ並ぶ。
pub fn agent_catalog(defs: &Defs) -> Graph {
    let mut g = Graph::new("agents", "エージェント");
    g.subtitle = format!("{} 件", defs.agents.len());
    for a in &defs.agents {
        let mut n = Node::new(&a.name, &a.name, Role::Agent(a.name.clone()));
        n.does = a.description.clone();
        n.model = a.model.clone();
        n.defined = true;
        if !a.tools.is_empty() {
            n.info = format!("ツール: {}", a.tools.join(", "));
        }
        g.add(n);
    }
    g
}

/// SIM に並べるグラフ：手順のあるスキル、手順のないスキル、エージェント一覧の順。
/// `home` があれば、パスの先頭をホームにして短く見せる。
pub fn definitions(defs: &Defs, home: Option<&std::path::Path>) -> Vec<Graph> {
    let mut playbooks: Vec<Graph> = Vec::new();
    let mut plain: Vec<Graph> = Vec::new();
    for s in &defs.skills {
        let mut g = from_skill(s, defs);
        if let Some(rest) = home.and_then(|h| s.path.strip_prefix(h).ok()) {
            g.subtitle = format!("~/{}", rest.display());
        }
        if s.steps.is_some() {
            playbooks.push(g)
        } else {
            plain.push(g)
        }
    }
    playbooks.extend(plain);
    if !defs.agents.is_empty() {
        playbooks.push(agent_catalog(defs));
    }
    playbooks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defs::{AgentDef, StepDef};
    use std::path::PathBuf;

    fn g_with(n: usize, edges: &[(usize, usize)]) -> Graph {
        let mut g = Graph::new("g", "g");
        for i in 0..n {
            g.add(Node::new(&format!("n{i}"), &format!("n{i}"), Role::Main));
        }
        for &(a, b) in edges {
            g.link(a, b, EdgeKind::Then);
        }
        g
    }

    fn shape(rows: &[Vec<Block>]) -> Vec<Vec<String>> {
        rows.iter()
            .map(|r| {
                r.iter()
                    .map(|b| match b {
                        Block::One(i) => i.to_string(),
                        Block::Loop(m) => format!("{m:?}"),
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn finds_strongly_connected_components() {
        let comp = components(5, &[(0, 1), (1, 2), (2, 1), (2, 3), (3, 3)]);
        assert_eq!(comp[1], comp[2]);
        assert_ne!(comp[0], comp[1]);
        assert_ne!(comp[3], comp[1]);
        assert_ne!(comp[4], comp[3]);
    }

    #[test]
    fn lays_out_chains_branches_and_loops() {
        // 0 → 1 → 2 ⇄ 3 → 4、0 → 5（1 と並ぶ）
        let g = g_with(6, &[(0, 1), (1, 2), (2, 3), (3, 2), (3, 4), (0, 5)]);
        assert_eq!(
            shape(&layout(&g)),
            [vec!["0"], vec!["1", "5"], vec!["[2, 3]"], vec!["4"]]
        );
        assert_eq!(g.order(), [0, 1, 5, 2, 3, 4]);
        assert_eq!(back_edges(&g, &[2, 3]), [(3, 2)]);
    }

    #[test]
    fn longest_path_pushes_joins_down() {
        // 0 → 1 → 2、0 → 2：2 は 1 の下
        let g = g_with(3, &[(0, 1), (1, 2), (0, 2)]);
        assert_eq!(shape(&layout(&g)), [vec!["0"], vec!["1"], vec!["2"]]);
    }

    #[test]
    fn isolated_nodes_go_last_one_per_row_and_replies_are_ignored() {
        let mut g = g_with(4, &[(0, 1)]);
        g.link(1, 0, EdgeKind::Reply);
        assert_eq!(shape(&layout(&g)), [vec!["0"], vec!["1"], vec!["2"], vec!["3"]]);
        let lone = g_with(1, &[(0, 0)]);
        assert_eq!(shape(&layout(&lone)), [vec!["[0]"]]);
        assert!(layout(&Graph::new("e", "e")).is_empty());
    }

    #[test]
    fn link_counts_repeats() {
        let mut g = g_with(2, &[]);
        g.link(0, 1, EdgeKind::Handoff);
        g.link(0, 1, EdgeKind::Handoff).deviation = true;
        assert_eq!((g.edges.len(), g.edges[0].count, g.edges[0].deviation), (1, 2, true));
    }

    #[test]
    fn visits_finish_with_the_last_tool_result() {
        let mut v = Visit::start(None, 0);
        v.tools.push(Tool {
            name: "Bash".into(),
            call_id: "1".into(),
            state: State::Failed,
        });
        v.tools.push(Tool {
            name: "Read".into(),
            call_id: "2".into(),
            state: State::Running,
        });
        v.finish(10);
        assert_eq!(
            (v.state, v.tools[1].state, v.ended_ms),
            (State::Failed, State::Done, Some(10))
        );
    }

    fn defs() -> Defs {
        Defs {
            agents: vec![AgentDef {
                name: "reviewer".into(),
                description: "読む".into(),
                model: Some("claude-fable-5-2".into()),
                tools: vec!["Read".into()],
                path: PathBuf::from("/a/reviewer.md"),
            }],
            ..Defs::default()
        }
    }

    fn step(id: &str, by: Role, next: &[&str]) -> StepDef {
        StepDef {
            id: id.into(),
            by,
            does: format!("{id} する"),
            next: next.iter().map(|s| s.to_string()).collect(),
            model: None,
        }
    }

    #[test]
    fn builds_a_playbook_graph() {
        let skill = SkillDef {
            name: "ship".into(),
            description: String::new(),
            path: PathBuf::from("/s/ship/SKILL.md"),
            steps: Some(vec![
                step("plan", Role::Main, &["implement"]),
                step("implement", Role::Agent("implementer".into()), &["review"]),
                step("review", Role::Agent("reviewer".into()), &["implement", "done"]),
            ]),
            warnings: vec!["注意".into()],
        };
        let g = from_skill(&skill, &defs());
        assert_eq!(g.nodes.len(), 3);
        assert_eq!(g.nodes[2].model.as_deref(), Some("claude-fable-5-2"));
        assert!(g.nodes[1].notes[0].contains("implementer"));
        assert_eq!(shape(&layout(&g)), [vec!["0"], vec!["[1, 2]"]]);
        assert_eq!(g.state(), State::Idle);
        assert_eq!(g.warnings, ["注意"]);
    }

    #[test]
    fn orders_definition_lanes() {
        let mut d = defs();
        d.skills = vec![
            SkillDef {
                name: "plain".into(),
                description: String::new(),
                path: PathBuf::from("/home/me/.claude/skills/plain/SKILL.md"),
                steps: None,
                warnings: vec![],
            },
            SkillDef {
                name: "flow".into(),
                description: String::new(),
                path: PathBuf::from("/p/.claude/skills/flow/SKILL.md"),
                steps: Some(vec![step("a", Role::Main, &["done"])]),
                warnings: vec![],
            },
        ];
        let lanes = definitions(&d, Some(std::path::Path::new("/home/me")));
        assert_eq!(
            lanes.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(),
            ["skill:flow", "skill:plain", "agents"]
        );
        assert_eq!(lanes[1].subtitle, "~/.claude/skills/plain/SKILL.md");
    }

    #[test]
    fn skills_without_steps_and_agent_catalog() {
        let skill = SkillDef {
            name: "notes".into(),
            description: "メモ".into(),
            path: PathBuf::new(),
            steps: None,
            warnings: vec![],
        };
        let g = from_skill(&skill, &defs());
        assert_eq!((g.nodes.len(), g.nodes[0].does.as_str()), (1, "メモ"));
        let c = agent_catalog(&defs());
        assert_eq!(c.nodes[0].info, "ツール: Read");
    }
}
