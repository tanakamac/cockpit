// SPDX-License-Identifier: AGPL-3.0-only

package sim

import (
	"slices"
	"testing"

	"github.com/tanakamac/cockpit/internal/defs"
	"github.com/tanakamac/cockpit/internal/graph"
)

func playbook() *graph.Graph {
	step := func(id string, next ...string) defs.StepDef {
		return defs.StepDef{ID: id, By: defs.Role{Kind: defs.Main}, Next: next}
	}
	s := defs.SkillDef{Name: "ship", Playbook: true, Steps: []defs.StepDef{
		step("implement", "review"),
		step("review", "implement", "done"),
	}}
	return graph.FromSkill(&s, &defs.Defs{})
}

func TestWalksALoopAndFinishes(t *testing.T) {
	g := playbook()
	var s State
	if c := s.Candidates(g); !slices.Equal(c, []Target{0}) {
		t.Fatal(c)
	}
	s.Advance(g, 0) // implement
	s.Advance(g, 0) // review
	if c := s.Candidates(g); !slices.Equal(c, []Target{0, Done}) {
		t.Fatal(c)
	}
	s.Advance(g, 0) // implement（2周目）
	s.Advance(g, 0) // review
	if s.Advance(g, 5) {
		t.Error("advanced to a missing candidate")
	}
	if !s.Advance(g, 1) || !s.Finished || s.Candidates(g) != nil {
		t.Error("done")
	}
	shown := s.Apply(g)
	if len(shown.Nodes[0].Visits) != 2 || len(shown.Nodes[1].Visits) != 2 || shown.State() != graph.Done {
		t.Errorf("%+v", shown.Nodes)
	}
}

func TestMarksTheCurrentStepAndCandidates(t *testing.T) {
	g := playbook()
	var s State
	if b := s.Apply(g).Nodes[0].Badge; b != "[1]" {
		t.Error(b)
	}
	s.Advance(g, 0)
	s.Advance(g, 0)
	shown := s.Apply(g)
	if shown.Nodes[1].State() != graph.Running {
		t.Error("the current step is shown as running")
	}
	if shown.Nodes[0].State() != graph.Done || shown.Nodes[0].Badge != "[1]" {
		t.Error("passed step")
	}
	for _, n := range g.Nodes {
		if n.Badge != "" || len(n.Visits) != 0 {
			t.Error("the definition itself is untouched")
		}
	}
}

func TestGraphsWithoutAFlowHaveNoCandidates(t *testing.T) {
	g := playbook()
	for i := range g.Nodes {
		g.Nodes[i].Next = nil
	}
	var s State
	if s.Candidates(g) != nil {
		t.Error("candidates")
	}
	for _, n := range s.Apply(g).Nodes {
		if n.Badge != "" {
			t.Error("badge")
		}
	}
}

func TestUndoAndReset(t *testing.T) {
	g := playbook()
	var s State
	s.Advance(g, 0)
	s.Advance(g, 0)
	s.Advance(g, 1)
	if !s.Undo() || s.Finished || s.Current() != 1 {
		t.Error("undo finish")
	}
	if !s.Undo() || !s.Undo() || s.Undo() {
		t.Error("undo steps")
	}
	s.Advance(g, 0)
	s.Reset()
	if len(s.Path) != 0 || s.Finished {
		t.Error("reset")
	}
}
