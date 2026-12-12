// SPDX-License-Identifier: AGPL-3.0-only

// Package fixtures は見本のセッション。描画のテストと、PR 用のプレビュー画像（cockpit preview）に使う。
// 実物と同じくイベント列から組み立てるので、モデルの通し確認にもなる。
package fixtures

import (
	"fmt"

	"github.com/tanakamac/cockpit/internal/app"
	"github.com/tanakamac/cockpit/internal/defs"
	"github.com/tanakamac/cockpit/internal/event"
	"github.com/tanakamac/cockpit/internal/graph"
	"github.com/tanakamac/cockpit/internal/hub"
	"github.com/tanakamac/cockpit/internal/live"
)

type script struct {
	t   uint64
	out []hub.Stamped
}

func newScript(t uint64) *script {
	return &script{t: t, out: []hub.Stamped{{AtMs: t, Event: event.SessionStart{Interactive: true}}}}
}

func (s *script) wait(ms uint64) *script { s.t += ms; return s }

func (s *script) push(e event.Event) *script {
	s.t += 200
	s.out = append(s.out, hub.Stamped{AtMs: s.t, Event: e})
	return s
}

func (s *script) spawn(id, ty, model, desc string) *script {
	return s.push(event.AgentSpawn{Agent: id, AgentType: ty, Description: desc, Model: model})
}

// tool はツールを呼ぶ。ok が nil なら終わらせない。
func (s *script) tool(agent, tool string, ok *bool) *script {
	call := fmt.Sprintf("call-%d", len(s.out))
	s.push(event.ToolCall{Agent: agent, Tool: tool, CallID: call})
	if ok != nil {
		s.wait(1500).push(event.ToolDone{Agent: agent, Tool: tool, CallID: call, OK: *ok})
	}
	return s
}

func (s *script) done(agent string) *script {
	return s.wait(2000).push(event.TurnComplete{Agent: agent, Reason: "answer"})
}

var yes, no = true, false

func b(v bool) *bool { return &v }

// feature は Feature プレイブックを、実装→検証ループが4周目に入ったところまで進めた例。
func feature(t0 uint64) *graph.Graph {
	s := newScript(t0)
	s.tool("", "Read", &yes).tool("", "Grep", &yes)
	s.spawn("ex", "Explore", "claude-haiku-5-5", "既存の認証まわりを調べる").
		tool("ex", "Grep", &yes).tool("ex", "Read", &yes).done("ex")
	rounds := [][2]bool{{false, true}, {true, false}, {true, true}, {true, true}}
	for i, r := range rounds {
		apiOK, uiOK := r[0], r[1]
		api, ui := fmt.Sprintf("api%d", i), fmt.Sprintf("ui%d", i)
		s.spawn(api, "poteto-agent", "claude-sonnet-5-5", "API を実装（ログイン）")
		if i < 2 {
			s.spawn(ui, "impl-ui", "claude-sonnet-5-5", "ログイン画面を実装")
		}
		s.tool(api, "Edit", &yes).tool(api, "Bash", &yes)
		if i < 2 {
			s.tool(ui, "Edit", &yes).tool(ui, "Bash", b(uiOK)).done(ui)
		}
		if i == 3 {
			// 4周目は実行中。
			s.tool(api, "Bash", nil)
			break
		}
		s.tool(api, "Bash", b(apiOK)).done(api)
		s.tool("", "Bash", b(apiOK && uiOK))
	}
	return live.Build("7f3a91c2-feature", "/Users/me/shop-web", s.out)
}

// bugfix は同じ修正を5周くり返して、NG のまま止まったバグ修正の例。
func bugfix(t0 uint64) *graph.Graph {
	s := newScript(t0)
	s.spawn("re", "reproducer", "claude-haiku-5-5", "二重送信を再現").tool("re", "Bash", &yes).done("re")
	for i := range 5 {
		id := fmt.Sprintf("fix%d", i)
		s.spawn(id, "fixer", "claude-sonnet-5-5", "ボタンの二重送信を直す").
			tool(id, "Edit", &yes).tool(id, "Bash", &no).done(id)
	}
	s.done("")
	return live.Build("c41d07be-bugfix", "/Users/me/form-lib", s.out)
}

const t0 = 1_765_000_000_000

// SampleApp は見本の画面状態と、そのときの「現在時刻」。
func SampleApp() (*app.App, uint64) {
	a := app.New("/tmp/cockpit.sock")
	a.SetGraphs([]*graph.Graph{feature(t0), bugfix(t0 + 60_000)})
	// 実行中の API 実装ノードを選んだ状態にする。
	a.Handle(app.Key{Kind: app.KeyDown})
	a.Handle(app.Key{Kind: app.KeyDown})
	a.Sent["7f3a91c2-feature"] = []string{"リダイレクト先は /dashboard にして"}
	return a, t0 + 26*60_000 + 40_000
}

// SampleAppTyping は2つ目のセッションを選び、送信文を入力している途中の状態。
func SampleAppTyping() (*app.App, uint64) {
	a, now := SampleApp()
	a.Handle(app.Key{Kind: app.KeyRight})
	a.Handle(app.Key{Kind: app.KeyEnter})
	for _, c := range "原因の調査からやり直して" {
		a.Handle(app.Char(c))
	}
	return a, now
}

// reviewLoop は実装とレビューを3往復しているセッション（ループ枠の見本）。
func reviewLoop(t0 uint64) *graph.Graph {
	s := newScript(t0)
	for i := range 3 {
		im, rv := fmt.Sprintf("im%d", i), fmt.Sprintf("rv%d", i)
		s.spawn(im, "implement", "claude-sonnet-5-5", "小さな単位で実装する").
			tool(im, "Edit", &yes).tool(im, "Bash", &yes).done(im)
		s.spawn(rv, "review", "claude-fable-5-2", "差分を読み、問題があれば差し戻す").tool(rv, "Read", &yes)
		if i < 2 {
			s.done(rv)
		}
	}
	return live.Build("5be0c1a9-review", "/Users/me/shop-api", s.out)
}

// SampleLoopApp はループ枠の見本を選んだ状態。
func SampleLoopApp() (*app.App, uint64) {
	a := app.New("/tmp/cockpit.sock")
	a.SetGraphs([]*graph.Graph{reviewLoop(t0)})
	return a, t0 + 9*60_000
}

const ship = `---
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
`

func must[T any](v T, err error) T {
	if err != nil {
		panic(err)
	}
	return v
}

// SampleSimApp は SIM の見本：実装 → 検査 → レビュー → QA のプレイブックを、差し戻しのループに入ったところまで進めた状態。
func SampleSimApp() (*app.App, uint64) {
	var d defs.Defs
	for _, a := range [][4]string{
		{"implementer", "claude-sonnet-5-5", "小さな単位で実装してコミットする", "Read, Edit, Bash"},
		{"reviewer", "claude-fable-5-2", "差分を読み、問題があれば差し戻す", "Read, Grep"},
		{"qa", "claude-haiku-5-5", "実際に動かして確かめる", "Bash"},
	} {
		md := fmt.Sprintf("---\nname: %s\nmodel: %s\ndescription: %s\ntools: %s\n---\n", a[0], a[1], a[2], a[3])
		d.Agents = append(d.Agents, must(defs.ParseAgent("/Users/me/shop-web/.claude/agents/"+a[0]+".md", md)))
	}
	names := d.AgentNames()
	notes := "---\nname: release-notes\ndescription: タグ間のコミットからリリースノートを書く\n---\n"
	d.Skills = []defs.SkillDef{
		must(defs.ParseSkill("/Users/me/shop-web/.claude/skills/ship/SKILL.md", ship, names)),
		must(defs.ParseSkill("/Users/me/.claude/skills/release-notes/SKILL.md", notes, names)),
	}
	a := app.New("/tmp/cockpit.sock")
	a.View = app.Sim
	a.SetDefinitions(graph.Definitions(&d, "/Users/me"))
	// plan → implement → check → review → implement（差し戻し）→ check → review（2周目）まで進める。
	for range 7 {
		a.Handle(app.Key{Kind: app.KeyEnter})
	}
	return a, 0
}
