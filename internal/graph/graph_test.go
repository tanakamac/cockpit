// SPDX-License-Identifier: AGPL-3.0-only

package graph

import (
	"fmt"
	"slices"
	"strings"
	"testing"

	"github.com/tanakamac/cockpit/internal/defs"
)

func gWith(n int, edges ...[2]int) *Graph {
	g := New("g", "g")
	for i := range n {
		key := fmt.Sprintf("n%d", i)
		g.Add(NewNode(key, key, defs.Role{Kind: defs.Main}))
	}
	for _, e := range edges {
		g.Link(e[0], e[1], Then)
	}
	return g
}

// shape は段の並びを文字にする：1つなら "3"、ループなら "[2 3]"。
func shape(rows [][]Block) string {
	var out []string
	for _, r := range rows {
		var row []string
		for _, b := range r {
			if b.Loop {
				row = append(row, fmt.Sprint(b.Members))
			} else {
				row = append(row, fmt.Sprint(b.Members[0]))
			}
		}
		out = append(out, strings.Join(row, ","))
	}
	return strings.Join(out, " / ")
}

func TestFindsStronglyConnectedComponents(t *testing.T) {
	c := Components(5, [][2]int{{0, 1}, {1, 2}, {2, 1}, {2, 3}, {3, 3}})
	if c[1] != c[2] || c[0] == c[1] || c[3] == c[1] || c[4] == c[3] {
		t.Error(c)
	}
}

func TestLargeChainsDoNotOverflowTheStack(t *testing.T) {
	const n = 200_000
	var edges [][2]int
	for i := range n - 1 {
		edges = append(edges, [2]int{i, i + 1})
	}
	edges = append(edges, [2]int{n - 1, 0})
	c := Components(n, edges)
	if c[0] != c[n-1] {
		t.Error("one big loop")
	}
}

func TestLaysOutChainsBranchesAndLoops(t *testing.T) {
	// 0 → 1 → 2 ⇄ 3 → 4、0 → 5（1 と並ぶ）
	g := gWith(6, [2]int{0, 1}, [2]int{1, 2}, [2]int{2, 3}, [2]int{3, 2}, [2]int{3, 4}, [2]int{0, 5})
	if s := shape(Layout(g)); s != "0 / 1,5 / [2 3] / 4" {
		t.Error(s)
	}
	if o := g.Order(); !slices.Equal(o, []int{0, 1, 5, 2, 3, 4}) {
		t.Error(o)
	}
	if b := BackEdges(g, []int{2, 3}); !slices.Equal(b, [][2]int{{3, 2}}) {
		t.Error(b)
	}
}

func TestLongestPathPushesJoinsDown(t *testing.T) {
	// 0 → 1 → 2、0 → 2：2 は 1 の下
	if s := shape(Layout(gWith(3, [2]int{0, 1}, [2]int{1, 2}, [2]int{0, 2}))); s != "0 / 1 / 2" {
		t.Error(s)
	}
}

func TestIsolatedNodesGoLastOnePerRowAndRepliesAreIgnored(t *testing.T) {
	g := gWith(4, [2]int{0, 1})
	g.Link(1, 0, Reply)
	if s := shape(Layout(g)); s != "0 / 1 / 2 / 3" {
		t.Error(s)
	}
	if s := shape(Layout(gWith(1, [2]int{0, 0}))); s != "[0]" {
		t.Error(s)
	}
	if Layout(New("e", "e")) != nil {
		t.Error("empty")
	}
}

func TestLinkCountsRepeats(t *testing.T) {
	g := gWith(2)
	g.Link(0, 1, Handoff)
	g.Link(0, 1, Handoff).Deviation = true
	if len(g.Edges) != 1 || g.Edges[0].Count != 2 || !g.Edges[0].Deviation {
		t.Errorf("%+v", g.Edges)
	}
}

func TestVisitsFinishWithTheLastToolResult(t *testing.T) {
	v := StartVisit("", 0)
	v.Tools = append(v.Tools, Tool{"Bash", "1", Failed}, Tool{"Read", "2", Running})
	v.Finish(10)
	if v.State != Failed || v.Tools[1].State != Done || !v.Ended || v.EndedMs != 10 {
		t.Errorf("%+v", v)
	}
}

func TestCloneIsDeep(t *testing.T) {
	g := gWith(1)
	g.Nodes[0].Visits = []Visit{StartVisit("", 0)}
	c := g.Clone()
	c.Nodes[0].Visits[0].State = Done
	c.Nodes[0].Badge = "x"
	if g.Nodes[0].Visits[0].State != Running || g.Nodes[0].Badge != "" {
		t.Error("clone shares state")
	}
}

func testDefs() *defs.Defs {
	return &defs.Defs{Agents: []defs.AgentDef{{
		Name: "reviewer", Description: "読む", Model: "claude-fable-5-2", Tools: []string{"Read"}, Path: "/a/reviewer.md",
	}}}
}

func step(id string, by defs.Role, next ...string) defs.StepDef {
	return defs.StepDef{ID: id, By: by, Does: id + " する", Next: next}
}

func TestBuildsAPlaybookGraph(t *testing.T) {
	s := defs.SkillDef{Name: "ship", Path: "/s/ship/SKILL.md", Playbook: true, Warnings: []string{"注意"},
		Steps: []defs.StepDef{
			step("plan", defs.Role{Kind: defs.Main}, "implement"),
			step("implement", defs.Role{Kind: defs.Agent, Name: "implementer"}, "review"),
			step("review", defs.Role{Kind: defs.Agent, Name: "reviewer"}, "implement", "done"),
		}}
	g := FromSkill(&s, testDefs())
	if len(g.Nodes) != 3 || g.Nodes[2].Model != "claude-fable-5-2" || !strings.Contains(g.Nodes[1].Notes[0], "implementer") {
		t.Errorf("%+v", g.Nodes)
	}
	if sh := shape(Layout(g)); sh != "0 / [1 2]" {
		t.Error(sh)
	}
	if g.State() != Idle || !slices.Equal(g.Warnings, []string{"注意"}) {
		t.Error("state/warnings")
	}
}

func TestOrdersDefinitionLanes(t *testing.T) {
	d := testDefs()
	d.Skills = []defs.SkillDef{
		{Name: "plain", Path: "/home/me/.claude/skills/plain/SKILL.md"},
		{Name: "flow", Path: "/p/.claude/skills/flow/SKILL.md", Playbook: true, Steps: []defs.StepDef{step("a", defs.Role{Kind: defs.Main}, "done")}},
	}
	lanes := Definitions(d, "/home/me")
	var ids []string
	for _, g := range lanes {
		ids = append(ids, g.ID)
	}
	if !slices.Equal(ids, []string{"skill:flow", "skill:plain", "agents"}) {
		t.Error(ids)
	}
	if lanes[1].Subtitle != "~/.claude/skills/plain/SKILL.md" {
		t.Error(lanes[1].Subtitle)
	}
}

func TestSkillsWithoutStepsAndAgentCatalog(t *testing.T) {
	g := FromSkill(&defs.SkillDef{Name: "notes", Description: "メモ"}, testDefs())
	if len(g.Nodes) != 1 || g.Nodes[0].Does != "メモ" {
		t.Errorf("%+v", g.Nodes)
	}
	if c := AgentCatalog(testDefs()); c.Nodes[0].Info != "ツール: Read" {
		t.Error(c.Nodes[0].Info)
	}
}
