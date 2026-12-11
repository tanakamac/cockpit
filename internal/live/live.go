// SPDX-License-Identifier: AGPL-3.0-only

// Package live は実行中のセッションのイベント列から作業グラフを組み立てる。
//
//   - main（メインセッション）と、起動されたエージェントごとのノード（名前があれば名前、なければ種類）
//   - 起動（Spawn）：親 → 子
//   - 時間の前後（Then）：同じ親から、前の組が終わってから次を起動したら、前の組 → 次。
//     重なった時間に起動したものは同じ組（並列）
//   - 同じノードがもう一度起動されたら、新しい箱を作らず周回（Visit）を足す。
//     その結果、A → B → A のような往復は Then の閉路になり、配置でループとして畳まれる
package live

import (
	"fmt"
	"path/filepath"
	"slices"

	"github.com/tanakamac/cockpit/internal/defs"
	"github.com/tanakamac/cockpit/internal/event"
	"github.com/tanakamac/cockpit/internal/graph"
	"github.com/tanakamac/cockpit/internal/hub"
)

// Main は main ノードの番号。
const Main = 0

// maxToolsPerVisit は1周の中で覚えておくツールの数。
const maxToolsPerVisit = 50

// waves は親ごとの、ひとつ前の組と今の組。
type waves struct{ prev, cur map[int][]int }

// Build はセッション1つのグラフを作る。
func Build(id, cwd string, events []hub.Stamped) *graph.Graph {
	title := filepath.Base(cwd)
	if cwd == "" || title == "/" || title == "." {
		title = event.Short(id)
	}
	g := graph.New(id, title)
	g.Subtitle = event.Short(id)
	if len(events) > 0 {
		g.StartedMs = events[0].AtMs
	}
	m := graph.NewNode("main", "main", defs.Role{Kind: defs.Main})
	m.Does = "全体を指揮するオーケストレーター"
	g.Add(m)
	byAgent := map[string]int{}
	w := waves{prev: map[int][]int{}, cur: map[int][]int{}}
	// nodeOf はエージェント ID からノード番号へ。ID なしは main、知らない ID は -1（無視する）。
	nodeOf := func(agent string) int {
		if agent == "" {
			return Main
		}
		if i, ok := byAgent[agent]; ok {
			return i
		}
		return -1
	}

	for _, st := range events {
		at := st.AtMs
		switch e := st.Event.(type) {
		case event.SessionStart:
			g.Ended = false
		case event.SessionEnd:
			g.Ended = true
			for i := range g.Nodes {
				if v := g.Nodes[i].Current(); v != nil && v.State == graph.Running {
					v.Finish(at)
				}
			}
		case event.AgentSpawn:
			parent := Main
			if i, ok := byAgent[e.Parent]; ok && e.Parent != "" {
				parent = i
			}
			wake(g, parent, at)
			idx := spawn(g, &w, parent, e.AgentType, at, e.Agent)
			n := &g.Nodes[idx]
			if e.Description != "" {
				n.Does = e.Description
			}
			if e.Model != "" {
				n.Model = e.Model
			}
			if e.Agent != "" {
				byAgent[e.Agent] = idx
			}
		case event.ToolCall:
			if idx := nodeOf(e.Agent); idx >= 0 {
				wake(g, idx, at)
				if v := g.Nodes[idx].Current(); v != nil {
					if len(v.Tools) >= maxToolsPerVisit {
						v.Tools = slices.Delete(v.Tools, 0, 1)
					}
					v.Tools = append(v.Tools, graph.Tool{Name: e.Tool, CallID: e.CallID, State: graph.Running})
				}
			}
		case event.ToolDone:
			if idx := nodeOf(e.Agent); idx >= 0 {
				if v := g.Nodes[idx].Current(); v != nil {
					for i := len(v.Tools) - 1; i >= 0; i-- {
						if v.Tools[i].CallID == e.CallID {
							v.Tools[i].State = graph.Failed
							if e.OK {
								v.Tools[i].State = graph.Done
							}
							break
						}
					}
				}
			}
		case event.TurnComplete:
			if idx := nodeOf(e.Agent); idx >= 0 {
				if v := g.Nodes[idx].Current(); v != nil && v.State == graph.Running {
					v.Finish(at)
				}
			}
		}
	}
	return g
}

// wake は main を待機中から動かす。周回としては数えない（main の「周回」は意味を持たないため）。
func wake(g *graph.Graph, idx int, at uint64) {
	n := &g.Nodes[idx]
	if n.IsMain() && n.State() != graph.Running {
		n.Visits = []graph.Visit{graph.StartVisit("", at)}
	}
}

func spawn(g *graph.Graph, w *waves, parent int, agentType string, at uint64, agent string) int {
	idx := g.Find(agentType)
	if idx >= 0 && g.Nodes[idx].State() != graph.Running {
		g.Nodes[idx].Visits = append(g.Nodes[idx].Visits, graph.StartVisit(agent, at))
	} else {
		// 同じ種類が並列で動いているときは、別の箱にする（名前に番号を付ける）。
		key := agentType
		for k := 2; g.Find(key) >= 0; k++ {
			key = fmt.Sprintf("%s#%d", agentType, k)
		}
		n := graph.NewNode(key, agentType, defs.Role{Kind: defs.Agent, Name: agentType})
		n.Visits = []graph.Visit{graph.StartVisit(agent, at)}
		idx = g.Add(n)
	}
	g.Link(parent, idx, graph.Spawn)

	// 今の組がまだ動いていれば並列として加わる。そうでなければ新しい組を始める。
	cur := w.cur[parent]
	busy := slices.ContainsFunc(cur, func(i int) bool { return i != idx && g.Nodes[i].State() == graph.Running })
	if !busy && len(cur) > 0 {
		w.prev[parent] = cur
		cur = nil
	}
	if !slices.Contains(cur, idx) {
		cur = append(cur, idx)
	}
	w.cur[parent] = cur
	// 前の組に自分も入っていたなら、同じ組み合わせの繰り返し（並列の周回）なので線は引かない。
	prev := w.prev[parent]
	if !slices.Contains(prev, idx) {
		for _, p := range prev {
			g.Link(p, idx, graph.Then)
		}
	}
	return idx
}
