// SPDX-License-Identifier: AGPL-3.0-only

package live

import (
	"fmt"
	"strings"
	"testing"

	"github.com/tanakamac/cockpit/internal/event"
	"github.com/tanakamac/cockpit/internal/graph"
	"github.com/tanakamac/cockpit/internal/hub"
)

type script struct {
	t   uint64
	out []hub.Stamped
}

func newScript() *script { return &script{t: 1000} }

func (s *script) at(e event.Event) *script {
	s.t += 10
	s.out = append(s.out, hub.Stamped{AtMs: s.t, Event: e})
	return s
}

func (s *script) spawn(id, ty string) *script {
	return s.at(event.AgentSpawn{Agent: id, AgentType: ty, Description: ty + " の仕事", Model: "sonnet"})
}

// tool はツールを呼ぶ。ok が nil なら終わらせない。
func (s *script) tool(id, call string, ok *bool) *script {
	s.at(event.ToolCall{Agent: id, Tool: "Bash", CallID: call})
	if ok != nil {
		s.at(event.ToolDone{Agent: id, Tool: "Bash", CallID: call, OK: *ok})
	}
	return s
}

func (s *script) done(id string) *script {
	return s.at(event.TurnComplete{Agent: id, Reason: "answer", DurationMs: 10})
}

func (s *script) graph() *graph.Graph { return Build("s", "/w/proj", s.out) }

func rows(g *graph.Graph) string {
	var out []string
	for _, r := range graph.Layout(g) {
		var row []string
		for _, b := range r {
			var keys []string
			for _, i := range b.Members {
				keys = append(keys, g.Nodes[i].Key)
			}
			if b.Loop {
				row = append(row, "↻"+strings.Join(keys, "+"))
			} else {
				row = append(row, keys[0])
			}
		}
		out = append(out, strings.Join(row, ","))
	}
	return strings.Join(out, " / ")
}

func expect(t *testing.T, got, want string) {
	t.Helper()
	if got != want {
		t.Errorf("got %q want %q", got, want)
	}
}

func TestSequentialAgentsStackVertically(t *testing.T) {
	g := newScript().spawn("a1", "Explore").done("a1").spawn("a2", "Plan").done("a2").done("").graph()
	expect(t, rows(g), "main / Explore / Plan")
	expect(t, g.Title, "proj")
	if g.State() != graph.Done {
		t.Error(g.State())
	}
}

func TestOverlappingSiblingsShareARow(t *testing.T) {
	g := newScript().spawn("e", "Explore").done("e").spawn("a1", "api").spawn("a2", "ui").done("a2").graph()
	expect(t, rows(g), "main / Explore / api,ui")
	if g.Nodes[Main].State() != graph.Running {
		t.Error("main should be running")
	}
}

func TestRepeatingTheSameAgentAddsVisits(t *testing.T) {
	s := newScript()
	for i, ok := range []bool{false, false, true} {
		id := fmt.Sprintf("w%d", i)
		s.spawn(id, "worker").tool(id, fmt.Sprintf("c%d", i), &ok).done(id)
	}
	g := s.graph()
	expect(t, rows(g), "main / worker")
	var states []graph.State
	for _, v := range g.Nodes[1].Visits {
		states = append(states, v.State)
	}
	expect(t, fmt.Sprint(states), fmt.Sprint([]graph.State{graph.Failed, graph.Failed, graph.Done}))
}

func TestAlternatingAgentsFormALoop(t *testing.T) {
	s := newScript()
	for i := range 3 {
		s.spawn(fmt.Sprintf("i%d", i), "implement").done(fmt.Sprintf("i%d", i))
		s.spawn(fmt.Sprintf("r%d", i), "review").done(fmt.Sprintf("r%d", i))
	}
	g := s.graph()
	expect(t, rows(g), "main / ↻implement+review")
	if n := graph.LoopCount(g, []int{1, 2}); n != 3 {
		t.Error(n)
	}
}

func TestRepeatingAParallelGroupCountsVisitsWithoutALoop(t *testing.T) {
	s := newScript()
	for i := range 3 {
		a, b := fmt.Sprintf("a%d", i), fmt.Sprintf("b%d", i)
		s.spawn(a, "api").spawn(b, "ui").done(a).done(b)
	}
	g := s.graph()
	expect(t, rows(g), "main / api,ui")
	if len(g.Nodes[1].Visits) != 3 || len(g.Nodes[2].Visits) != 3 {
		t.Error("visits")
	}
}

func TestParallelInstancesOfTheSameTypeGetTheirOwnBoxes(t *testing.T) {
	expect(t, rows(newScript().spawn("a", "worker").spawn("b", "worker").graph()), "main / worker,worker#2")
}

func TestNestedSpawnsAttachToTheirParent(t *testing.T) {
	s := newScript().spawn("a1", "lead")
	s.at(event.AgentSpawn{Agent: "b1", Parent: "a1", AgentType: "helper"})
	expect(t, rows(s.graph()), "main / lead / helper")
}

func TestSessionEndSettlesEverythingAndUnknownAgentsAreIgnored(t *testing.T) {
	no := false
	g := newScript().spawn("a1", "Explore").tool("a1", "t", nil).tool("ghost", "g", &no).at(event.SessionEnd{}).graph()
	if !g.Ended || g.State() != graph.Done || g.Nodes[1].Current().Tools[0].State != graph.Done {
		t.Errorf("%+v", g.Nodes[1])
	}
}

func TestKeepsAtMostTheToolLimit(t *testing.T) {
	s := newScript().spawn("a", "worker")
	for i := range maxToolsPerVisit + 3 {
		s.tool("a", fmt.Sprint(i), nil)
	}
	tools := s.graph().Nodes[1].Current().Tools
	if len(tools) != maxToolsPerVisit || tools[0].CallID != "3" {
		t.Error(len(tools), tools[0].CallID)
	}
}
