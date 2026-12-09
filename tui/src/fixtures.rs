// SPDX-License-Identifier: AGPL-3.0-only

//! 見本のセッション。描画のテストと、PR 用のプレビュー画像（`cockpit preview`）に使う。
//! 実物と同じくイベント列から組み立てるので、モデルの通し確認にもなる。

use crate::app::{App, Key};
use crate::event::Event;
use crate::graph::Graph;
use crate::hub::Stamped;
use crate::live::build;

struct Script {
    t: u64,
    out: Vec<Stamped>,
}

impl Script {
    fn new(t: u64) -> Script {
        Script {
            t,
            out: vec![Stamped {
                at_ms: t,
                event: Event::SessionStart { interactive: true },
            }],
        }
    }
    fn wait(&mut self, ms: u64) -> &mut Self {
        self.t += ms;
        self
    }
    fn push(&mut self, event: Event) -> &mut Self {
        self.t += 200;
        self.out.push(Stamped { at_ms: self.t, event });
        self
    }
    fn spawn(&mut self, id: &str, ty: &str, model: &str, desc: &str) -> &mut Self {
        self.push(Event::AgentSpawn {
            agent: Some(id.into()),
            parent: None,
            agent_type: ty.into(),
            description: desc.into(),
            model: Some(model.into()),
        })
    }
    fn tool(&mut self, agent: Option<&str>, tool: &str, ok: Option<bool>) -> &mut Self {
        let call = format!("call-{}", self.out.len());
        let agent = agent.map(str::to_owned);
        self.push(Event::ToolCall {
            agent: agent.clone(),
            tool: tool.into(),
            call_id: call.clone(),
        });
        if let Some(ok) = ok {
            self.wait(1_500).push(Event::ToolDone {
                agent,
                tool: tool.into(),
                call_id: call,
                ok,
            });
        }
        self
    }
    fn done(&mut self, agent: Option<&str>) -> &mut Self {
        self.wait(2_000).push(Event::TurnComplete {
            agent: agent.map(str::to_owned),
            reason: "answer".into(),
            duration_ms: 0,
        })
    }
}

/// pstack の Feature プレイブックを、実装→検証ループが4周目に入ったところまで進めた例。
fn feature(t0: u64) -> Graph {
    let mut s = Script::new(t0);
    s.tool(None, "Read", Some(true)).tool(None, "Grep", Some(true));
    s.spawn("ex", "Explore", "claude-haiku-5-5", "既存の認証まわりを調べる")
        .tool(Some("ex"), "Grep", Some(true))
        .tool(Some("ex"), "Read", Some(true))
        .done(Some("ex"));
    let rounds = [(false, true), (true, false), (true, true), (true, true)];
    for (i, (api_ok, ui_ok)) in rounds.iter().enumerate() {
        let (api, ui) = (format!("api{i}"), format!("ui{i}"));
        s.spawn(&api, "poteto-agent", "claude-sonnet-5-5", "API を実装（ログイン）");
        if i < 2 {
            s.spawn(&ui, "impl-ui", "claude-sonnet-5-5", "ログイン画面を実装");
        }
        s.tool(Some(&api), "Edit", Some(true))
            .tool(Some(&api), "Bash", Some(true));
        if i < 2 {
            s.tool(Some(&ui), "Edit", Some(true))
                .tool(Some(&ui), "Bash", Some(*ui_ok))
                .done(Some(&ui));
        }
        if i == 3 {
            // 4周目は実行中。
            s.tool(Some(&api), "Bash", None);
            break;
        }
        s.tool(Some(&api), "Bash", Some(*api_ok)).done(Some(&api));
        s.tool(None, "Bash", Some(*api_ok && *ui_ok));
    }
    build("7f3a91c2-feature", "/Users/me/shop-web", &s.out)
}

/// 同じ修正を5周くり返して、NG のまま止まったバグ修正の例。
fn bugfix(t0: u64) -> Graph {
    let mut s = Script::new(t0);
    s.spawn("re", "reproducer", "claude-haiku-5-5", "二重送信を再現")
        .tool(Some("re"), "Bash", Some(true))
        .done(Some("re"));
    for i in 0..5 {
        let id = format!("fix{i}");
        s.spawn(&id, "fixer", "claude-sonnet-5-5", "ボタンの二重送信を直す")
            .tool(Some(&id), "Edit", Some(true))
            .tool(Some(&id), "Bash", Some(false))
            .done(Some(&id));
    }
    s.done(None);
    build("c41d07be-bugfix", "/Users/me/form-lib", &s.out)
}

/// 見本の画面状態と、そのときの「現在時刻」。
pub fn sample_app() -> (App, u64) {
    let t0 = 1_765_000_000_000;
    let mut app = App::new("/tmp/cockpit.sock");
    app.set_graphs(vec![feature(t0), bugfix(t0 + 60_000)]);
    // 実行中の API 実装ノードを選んだ状態にする。
    app.handle(Key::Down);
    app.handle(Key::Down);
    app.sent.insert(
        "7f3a91c2-feature".into(),
        vec!["リダイレクト先は /dashboard にして".into()],
    );
    (app, t0 + 26 * 60_000 + 40_000)
}

/// 2つ目のセッションを選び、送信文を入力している途中の状態。
pub fn sample_app_typing() -> (App, u64) {
    let (mut app, now) = sample_app();
    app.handle(Key::Right);
    app.handle(Key::Enter);
    for c in "原因の調査からやり直して".chars() {
        app.handle(Key::Char(c));
    }
    (app, now)
}

/// 実装とレビューを3往復しているセッション（ループ枠の見本）。
fn review_loop(t0: u64) -> Graph {
    let mut s = Script::new(t0);
    for i in 0..3 {
        let (im, rv) = (format!("im{i}"), format!("rv{i}"));
        s.spawn(&im, "implement", "claude-sonnet-5-5", "小さな単位で実装する")
            .tool(Some(&im), "Edit", Some(true))
            .tool(Some(&im), "Bash", Some(true))
            .done(Some(&im));
        s.spawn(&rv, "review", "claude-fable-5-2", "差分を読み、問題があれば差し戻す")
            .tool(Some(&rv), "Read", Some(true));
        if i < 2 {
            s.done(Some(&rv));
        }
    }
    build("5be0c1a9-review", "/Users/me/shop-api", &s.out)
}

/// ループ枠の見本を選んだ状態。
pub fn sample_loop_app() -> (App, u64) {
    let t0 = 1_765_000_000_000;
    let mut app = App::new("/tmp/cockpit.sock");
    app.set_graphs(vec![review_loop(t0)]);
    (app, t0 + 9 * 60_000)
}

/// SIM の見本：実装 → 検査 → レビュー → QA のプレイブックを、差し戻しのループに入ったところまで進めた状態。
pub fn sample_sim_app() -> (App, u64) {
    use crate::defs::{parse_agent, parse_skill};
    use std::collections::HashSet;
    use std::path::Path;
    let agents = [
        (
            "implementer",
            "claude-sonnet-5-5",
            "小さな単位で実装してコミットする",
            "Read, Edit, Bash",
        ),
        (
            "reviewer",
            "claude-fable-5-2",
            "差分を読み、問題があれば差し戻す",
            "Read, Grep",
        ),
        ("qa", "claude-haiku-5-5", "実際に動かして確かめる", "Bash"),
    ]
    .map(|(name, model, desc, tools)| {
        let md = format!("---\nname: {name}\nmodel: {model}\ndescription: {desc}\ntools: {tools}\n---\n");
        parse_agent(Path::new(&format!("/Users/me/shop-web/.claude/agents/{name}.md")), &md).expect("agent")
    });
    let names: HashSet<String> = agents.iter().map(|a| a.name.clone()).collect();
    let ship = "\
---
name: ship
description: 実装からレビュー、QA まで
cockpit:
  steps:
    - id: plan
      by: main
      does: 影響範囲を追い、タスクに分ける
      next: [implement]
    - id: implement
      by: implementer
      does: 小さな単位で実装してコミットする
      next: [check]
    - id: check
      by: harness:test
      does: テストと Lint を通す
      next: [review, implement]
    - id: review
      by: reviewer
      does: 差分を読み、問題があれば差し戻す
      next: [implement, qa]
    - id: qa
      by: qa
      does: 実際に動かして確かめる
      next: [done]
---
";
    let notes = "---\nname: release-notes\ndescription: タグ間のコミットからリリースノートを書く\n---\n";
    let defs = crate::defs::Defs {
        skills: vec![
            parse_skill(
                Path::new("/Users/me/shop-web/.claude/skills/ship/SKILL.md"),
                ship,
                &names,
            )
            .expect("skill"),
            parse_skill(
                Path::new("/Users/me/.claude/skills/release-notes/SKILL.md"),
                notes,
                &names,
            )
            .expect("skill"),
        ],
        agents: agents.to_vec(),
        problems: vec![],
    };
    let mut app = App::new("/tmp/cockpit.sock");
    app.view = crate::app::View::Sim;
    app.set_definitions(crate::graph::definitions(&defs, Some(Path::new("/Users/me"))));
    // plan → implement → check → review → implement（差し戻し）→ check → review（2周目）まで進める。
    for key in [
        Key::Enter,
        Key::Enter,
        Key::Enter,
        Key::Enter,
        Key::Enter,
        Key::Enter,
        Key::Enter,
    ] {
        app.handle(key);
    }
    (app, 0)
}
