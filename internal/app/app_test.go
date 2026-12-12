// SPDX-License-Identifier: AGPL-3.0-only

package app

import (
	"fmt"
	"slices"
	"strings"
	"testing"

	"github.com/tanakamac/cockpit/internal/defs"
	"github.com/tanakamac/cockpit/internal/event"
	"github.com/tanakamac/cockpit/internal/graph"
	"github.com/tanakamac/cockpit/internal/hub"
	"github.com/tanakamac/cockpit/internal/live"
)

var (
	enter = Key{Kind: KeyEnter}
	tab   = Key{Kind: KeyTab}
	right = Key{Kind: KeyRight}
	left  = Key{Kind: KeyLeft}
	down  = Key{Kind: KeyDown}
	bs    = Key{Kind: KeyBackspace}
	esc   = Key{Kind: KeyEsc}
)

func session(id string, spawns ...string) *graph.Graph {
	var events []hub.Stamped
	for i, ty := range spawns {
		events = append(events, hub.Stamped{AtMs: uint64(i), Event: event.AgentSpawn{Agent: fmt.Sprintf("%s-%d", id, i), AgentType: ty}})
	}
	return live.Build(id, "/w", events)
}

func newApp() *App {
	a := New("/tmp/x.sock")
	a.SetGraphs([]*graph.Graph{session("s1", "a", "b"), session("s2")})
	return a
}

func playbook() *graph.Graph {
	step := func(id string, next ...string) defs.StepDef {
		return defs.StepDef{ID: id, By: defs.Role{Kind: defs.Main}, Next: next}
	}
	s := defs.SkillDef{Name: "ship", Playbook: true, Steps: []defs.StepDef{step("implement", "review"), step("review", "implement", "done")}}
	return graph.FromSkill(&s, &defs.Defs{})
}

func typeText(a *App, s string) {
	for _, c := range s {
		a.Handle(Char(c))
	}
}

func TestArrowsMoveBetweenSessionsAndNodes(t *testing.T) {
	a := newApp()
	if a.ActiveIndex() != 0 {
		t.Fatal(a.ActiveIndex())
	}
	a.Handle(down)
	a.Handle(down)
	a.Handle(down) // 端で止まる
	if n := a.SelectedNode(a.ActiveGraph()); n != 2 {
		t.Error(n)
	}
	a.Handle(right)
	if a.ActiveIndex() != 1 {
		t.Error("right")
	}
	a.Handle(right) // 端から先頭へ回る
	if a.ActiveIndex() != 0 {
		t.Error("wrap")
	}
	a.Handle(left)
	if a.ActiveIndex() != 1 {
		t.Error("left")
	}
}

func TestActiveSessionSurvivesReorderingUpdates(t *testing.T) {
	a := newApp()
	a.Handle(right)
	a.SetGraphs([]*graph.Graph{session("s0"), session("s1", "a"), session("s2")})
	if a.ActiveGraph().ID != "s2" {
		t.Error(a.ActiveGraph().ID)
	}
}

func TestEnterTypesAMessageAndSendsIt(t *testing.T) {
	a := newApp()
	if a.Handle(enter).Kind != None {
		t.Fatal("enter")
	}
	typeText(a, "hi!")
	a.Handle(bs)
	if !a.Typing || a.InputText() != "hi" {
		t.Fatal(a.InputText())
	}
	if a.Handle(Char('q')).Kind != None {
		t.Error("q is text while typing")
	}
	if a.Handle(tab); a.View != Live {
		t.Error("Tab is ignored while typing")
	}
	if got := a.Handle(enter); got != (Action{Kind: Send, Session: "s1", Text: "hiq"}) {
		t.Errorf("%+v", got)
	}
	if a.Typing || !slices.Equal(a.Sent["s1"], []string{"hiq"}) {
		t.Error("after send")
	}
}

func TestEscAndEmptyInputSendNothing(t *testing.T) {
	a := newApp()
	a.Handle(enter)
	a.Handle(Char('x'))
	a.Handle(esc)
	if a.Typing {
		t.Error("esc")
	}
	a.Handle(enter)
	a.Handle(Char(' '))
	if a.Handle(enter).Kind != None || len(a.Sent) != 0 {
		t.Error("empty")
	}
}

func TestCTogglesCollapsingTheOtherLanes(t *testing.T) {
	a := newApp()
	a.Handle(Char('c'))
	if !a.Live.Collapsed["s2"] || a.Live.Collapsed["s1"] {
		t.Error("collapse")
	}
	a.Handle(Char('c'))
	if len(a.Live.Collapsed) != 0 {
		t.Error("expand")
	}
	a.Handle(Char('c'))
	a.Handle(right) // 縮んだレーンへ移ると開く
	if a.Live.Collapsed["s2"] {
		t.Error("opens on focus")
	}
}

func TestQuittingAndNoSessions(t *testing.T) {
	a := New("/tmp/x.sock")
	if a.Handle(enter).Kind != None || a.Notice == "" {
		t.Error("no session")
	}
	if a.Handle(Char('q')).Kind != Quit || a.Handle(Key{Kind: KeyCtrlC}).Kind != Quit {
		t.Error("quit")
	}
}

func TestTabSwitchesViewsAndEachKeepsItsOwnLanes(t *testing.T) {
	a := newApp()
	a.SetDefinitions([]*graph.Graph{playbook()})
	a.Handle(right)
	a.Handle(tab)
	if a.View != Sim || a.ActiveGraph().ID != "skill:ship" {
		t.Error("sim")
	}
	a.Handle(tab)
	if a.ActiveGraph().ID != "s2" {
		t.Error("LIVE selection is kept")
	}
}

func TestSimKeysWalkThePlaybook(t *testing.T) {
	a := newApp()
	a.SetDefinitions([]*graph.Graph{playbook()})
	a.Handle(tab)
	a.Handle(enter) // 開始：implement
	a.Handle(enter) // review
	if a.Shown()[0].Nodes[1].State() != graph.Running {
		t.Error("current")
	}
	if a.SelectedNode(a.SimLanes.Graphs[0]) != 1 {
		t.Error("selection follows the current step")
	}
	a.Handle(Char('9'))
	if a.Notice == "" {
		t.Error("missing candidate")
	}
	a.Handle(Char('2')) // done
	if !a.SimState().Finished {
		t.Error("finished")
	}
	a.Handle(enter)
	if !strings.Contains(a.Notice, "最後まで") {
		t.Error(a.Notice)
	}
	a.Handle(bs)
	if a.SimState().Finished {
		t.Error("undo")
	}
	a.Handle(Char('r'))
	if a.SimState() != nil {
		t.Error("reset")
	}
	if a.Typing {
		t.Error("Enter never opens the input box in SIM")
	}
}
