// SPDX-License-Identifier: AGPL-3.0-only

package render

import (
	"slices"
	"strings"
	"testing"

	"github.com/tanakamac/cockpit/internal/app"
	"github.com/tanakamac/cockpit/internal/fixtures"
	F "github.com/tanakamac/cockpit/internal/frame"
)

func TestLaneWidthsPrioritiseTheActiveLane(t *testing.T) {
	for _, c := range []struct {
		n, active int
		collapsed []bool
		total     int
		want      []int
	}{
		{1, 0, []bool{false}, 100, []int{100}},
		{3, 1, []bool{false, false, false}, 140, []int{34, 70, 34}},
		{3, 0, []bool{false, false, false}, 100, []int{60, 34, 4}},
		{2, 0, []bool{false, true}, 100, []int{95, 4}},
	} {
		if got := LaneWidths(c.n, c.active, c.collapsed, c.total); !slices.Equal(got, c.want) {
			t.Errorf("%+v: %v", c, got)
		}
	}
}

func TestModelBadgesReadFamilyAndVersion(t *testing.T) {
	if l, c := ModelBadge("claude-sonnet-5-5"); l != "Sonnet 5.5" || c != F.Sonnet {
		t.Error(l)
	}
	if l, c := ModelBadge("haiku"); l != "Haiku" || c != F.Haiku {
		t.Error(l)
	}
	if l, _ := ModelBadge("claude-fable-5-2"); l != "Fable 5.2" {
		t.Error(l)
	}
	if _, c := ModelBadge("gpt-x"); c != F.Muted {
		t.Error(c)
	}
}

func contains(t *testing.T, text string, needles ...string) {
	t.Helper()
	for _, n := range needles {
		if !strings.Contains(text, n) {
			t.Errorf("missing %q in:\n%s", n, text)
		}
	}
}

func TestRendersTheSampleSessions(t *testing.T) {
	a, now := fixtures.SampleApp()
	contains(t, Render(a, now, 140, 50).Plain(),
		"cockpit", "セッション 2", "↻×4", "R4◐", "並列 ×2", "選択中", "✕Bash", "Sonnet 5.5", "サブエージェント")
}

func TestRendersALoopFrameWithItsReturnEdge(t *testing.T) {
	a, now := fixtures.SampleLoopApp()
	contains(t, Render(a, now, 120, 50).Plain(), "↻ ループ ×3", "↺ 戻る: review → implement", "implement", "review")
}

func TestRendersTheSimulation(t *testing.T) {
	a, now := fixtures.SampleSimApp()
	contains(t, Render(a, now, 140, 60).Plain(), " SIM ", "現在地 review", "[1] implement", "[2] qa", "7 手目", "↻ ループ ×2")
}

func TestRendersInputModeAndEmptyState(t *testing.T) {
	a, now := fixtures.SampleApp()
	a.Handle(app.Key{Kind: app.KeyEnter})
	for _, c := range "テストを直して" {
		a.Handle(app.Char(c))
	}
	contains(t, Render(a, now, 140, 50).Plain(), "› テストを直して")
	contains(t, Render(app.New("/tmp/c.sock"), 0, 100, 30).Plain(), "まだセッションがありません", "/tmp/c.sock")
}

func TestNarrowAndTinyScreensDoNotPanic(t *testing.T) {
	for _, mk := range []func() (*app.App, uint64){fixtures.SampleApp, fixtures.SampleAppTyping, fixtures.SampleSimApp, fixtures.SampleLoopApp} {
		a, now := mk()
		for _, s := range [][2]int{{20, 10}, {21, 11}, {30, 12}, {40, 12}, {60, 20}, {80, 24}, {200, 60}, {5, 5}, {0, 0}} {
			if f := Render(a, now, s[0], s[1]); f.Width != s[0] || f.Height != s[1] {
				t.Error(s)
			}
		}
	}
}
