// SPDX-License-Identifier: AGPL-3.0-only

// Package sim はシミュレーション：プレイブックの手順の上で「現在地」を手で1手ずつ進める。
//
// 手順を状態、next を遷移とみなした状態機械を、実行せずに辿る。分岐では候補に番号を振り、
// 選んだ方へ進む。戻る（取り消し）もできる。同じ手順に何度も来れば周回として数える。
package sim

import (
	"fmt"
	"slices"

	"github.com/tanakamac/cockpit/internal/defs"
	"github.com/tanakamac/cockpit/internal/graph"
)

// Target は次に進める先：手順の番号、または Done（プレイブックの終わり）。
type Target int

// Done は next の done（終わり）。
const Done Target = -1

type State struct {
	// Path は通った手順の列（最後が現在地）。空なら開始前。
	Path     []int
	Finished bool
}

// Current は現在地。開始前なら -1。
func (s *State) Current() int {
	if len(s.Path) == 0 {
		return -1
	}
	return s.Path[len(s.Path)-1]
}

// Candidates はいま選べる先。開始前なら最初の手順。
func (s *State) Candidates(g *graph.Graph) []Target {
	// 手順の流れがないグラフ（手順のないスキル、エージェント一覧）は辿れない。
	if s.Finished || !slices.ContainsFunc(g.Nodes, func(n graph.Node) bool { return len(n.Next) > 0 }) {
		return nil
	}
	cur := s.Current()
	if cur < 0 {
		return []Target{0}
	}
	var out []Target
	for _, n := range g.Nodes[cur].Next {
		if n == defs.Done {
			out = append(out, Done)
		} else if i := g.Find(n); i >= 0 {
			out = append(out, Target(i))
		}
	}
	return out
}

// Advance は k 番目（0始まり）の候補へ進む。進めなければ false。
func (s *State) Advance(g *graph.Graph, k int) bool {
	c := s.Candidates(g)
	if k < 0 || k >= len(c) {
		return false
	}
	if c[k] == Done {
		s.Finished = true
	} else {
		s.Path = append(s.Path, int(c[k]))
	}
	return true
}

// Undo は1手戻す。
func (s *State) Undo() bool {
	if s.Finished {
		s.Finished = false
		return true
	}
	if len(s.Path) == 0 {
		return false
	}
	s.Path = s.Path[:len(s.Path)-1]
	return true
}

func (s *State) Reset() { *s = State{} }

// Apply は現在地と通った道を、グラフの動いた記録（visits）として書き込んだ写しを返す。
// 現在地は「実行中」、通った手順は「完了」として描かれる。
func (s *State) Apply(g *graph.Graph) *graph.Graph {
	out := g.Clone()
	for i := range out.Nodes {
		out.Nodes[i].Visits = nil
	}
	for step, i := range s.Path {
		v := graph.StartVisit("", uint64(step))
		if step+1 != len(s.Path) || s.Finished {
			v.State = graph.Done
			v.Ended, v.EndedMs = true, uint64(step)
		}
		out.Nodes[i].Visits = append(out.Nodes[i].Visits, v)
	}
	for k, t := range s.Candidates(g) {
		if t != Done {
			out.Nodes[t].Badge = fmt.Sprintf("[%d]", k+1)
		}
	}
	return out
}
