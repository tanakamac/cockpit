// SPDX-License-Identifier: AGPL-3.0-only

// Package graph は作業グラフ。実行中のセッションも、スキル（プレイブック）の定義も、この1つの形で表す。
//
//   - ノード：手順、またはエージェントなどの役割。「誰が（role）」「何をするか（does）」を持つ
//   - 線：定義上の次（Planned）、起動（Spawn）、時間の前後（Then）、引き継ぎ（Handoff）、返答（Reply）
//   - 配置：返答以外の線で強連結成分を求め、互いに行き来できるノードの集まりを1つのループとして畳む。
//     畳んだあとのグラフは閉路がないので、上から下へ段に並べられる。
package graph

import (
	"fmt"
	"slices"
	"strings"

	"github.com/tanakamac/cockpit/internal/defs"
)

type State int

const (
	// Idle はまだ一度も動いていない。
	Idle State = iota
	Running
	Done
	Failed
)

type Tool struct {
	Name, CallID string
	State        State
}

// Visit はノードが1回動いた記録（実行中の1周、シミュレーションの1手）。
type Visit struct {
	AgentID   string
	State     State
	StartedMs uint64
	// Ended なら EndedMs に終わった時刻が入る。
	Ended   bool
	EndedMs uint64
	Tools   []Tool
}

func StartVisit(agentID string, at uint64) Visit {
	return Visit{AgentID: agentID, State: Running, StartedMs: at}
}

// Finish は終わらせる。最後に終わったツールが NG なら NG。
func (v *Visit) Finish(at uint64) {
	v.State = Done
	for i := len(v.Tools) - 1; i >= 0; i-- {
		if v.Tools[i].State != Running {
			if v.Tools[i].State == Failed {
				v.State = Failed
			}
			break
		}
	}
	v.Ended, v.EndedMs = true, at
	for i := range v.Tools {
		if v.Tools[i].State == Running {
			v.Tools[i].State = Done
		}
	}
}

// Elapsed は動いていた時間。まだ動いていれば now までの時間。
func (v *Visit) Elapsed(now uint64) uint64 {
	end := now
	if v.Ended {
		end = v.EndedMs
	}
	if end < v.StartedMs {
		return 0
	}
	return end - v.StartedMs
}

type Node struct {
	// Key はグラフの中で一意な名前（手順の id、エージェント名など）。
	Key   string
	Title string
	Role  defs.Role
	Does  string
	Model string
	// Next は定義上の次の手順（done を含みうる）。
	Next []string
	// Defined は定義に書かれたものか（実行中に初めて現れたものは false）。
	Defined bool
	Visits  []Visit
	// Info は補足の1行（エージェントの使えるツールなど）。
	Info string
	// Badge は名前の横に出す小さな印（シミュレーションの候補番号など）。
	Badge string
	// Notes は注意書き（定義の問題、定義からの逸脱など）。
	Notes []string
}

func NewNode(key, title string, role defs.Role) Node {
	return Node{Key: key, Title: title, Role: role}
}

func (n *Node) State() State {
	if len(n.Visits) == 0 {
		return Idle
	}
	return n.Visits[len(n.Visits)-1].State
}

// Current は最後の周回。まだ動いていなければ nil。
func (n *Node) Current() *Visit {
	if len(n.Visits) == 0 {
		return nil
	}
	return &n.Visits[len(n.Visits)-1]
}

func (n *Node) IsMain() bool { return n.Role.Kind == defs.Main }

type EdgeKind int

const (
	Planned EdgeKind = iota
	Spawn
	Then
	Handoff
	Reply
)

type Edge struct {
	From, To int
	Kind     EdgeKind
	Count    int
	// Deviation は定義にない動き。
	Deviation bool
}

type Graph struct {
	ID, Title, Subtitle string
	Nodes               []Node
	Edges               []Edge
	Ended               bool
	StartedMs           uint64
	// Warnings はグラフ全体への注意書き（定義の警告など）。
	Warnings []string
}

func New(id, title string) *Graph { return &Graph{ID: id, Title: title} }

// Clone は中身ごと複製する（ノードの周回やツールも別物になる）。
func (g *Graph) Clone() *Graph {
	c := *g
	c.Nodes = make([]Node, len(g.Nodes))
	for i, n := range g.Nodes {
		n.Next = slices.Clone(n.Next)
		n.Notes = slices.Clone(n.Notes)
		visits := make([]Visit, len(n.Visits))
		for j, v := range n.Visits {
			v.Tools = slices.Clone(v.Tools)
			visits[j] = v
		}
		n.Visits = visits
		c.Nodes[i] = n
	}
	c.Edges = slices.Clone(g.Edges)
	c.Warnings = slices.Clone(g.Warnings)
	return &c
}

func (g *Graph) Add(n Node) int {
	g.Nodes = append(g.Nodes, n)
	return len(g.Nodes) - 1
}

// Find はキーでノードを探す。なければ -1。
func (g *Graph) Find(key string) int {
	return slices.IndexFunc(g.Nodes, func(n Node) bool { return n.Key == key })
}

// Link は線を足す（同じ向き・種類の線があれば回数を増やす）。
func (g *Graph) Link(from, to int, kind EdgeKind) *Edge {
	for i := range g.Edges {
		if e := &g.Edges[i]; e.From == from && e.To == to && e.Kind == kind {
			e.Count++
			return e
		}
	}
	g.Edges = append(g.Edges, Edge{From: from, To: to, Kind: kind, Count: 1})
	return &g.Edges[len(g.Edges)-1]
}

func (g *Graph) State() State {
	seen := map[State]bool{}
	for i := range g.Nodes {
		seen[g.Nodes[i].State()] = true
	}
	for _, s := range []State{Running, Failed, Done} {
		if seen[s] {
			return s
		}
	}
	return Idle
}

// Order は上から下、左から右の順のノード番号。キーボードでの移動順。
func (g *Graph) Order() []int {
	var out []int
	for _, row := range Layout(g) {
		for _, b := range row {
			out = append(out, b.Members...)
		}
	}
	return out
}

// Block は段の中のかたまり：ノード1つ、またはループ。
type Block struct {
	// Members はメンバーのノード番号。ループなら元のノード順。
	Members []int
	// Loop は互いに行き来できるノードの集まり（自分への線だけのノードも含む）か。
	Loop bool
}

type pair struct{ a, b int }

// structural は配置に使う線（返答は「戻る」動きなので、段の決定とループの判定には使わない）。
func structural(g *Graph) []pair {
	var out []pair
	for _, e := range g.Edges {
		if e.Kind != Reply {
			out = append(out, pair{e.From, e.To})
		}
	}
	return out
}

// Components は強連結成分。各ノードの成分番号を返す（Tarjan のアルゴリズム、再帰なし）。
func Components(n int, edges [][2]int) []int {
	adj := make([][]int, n)
	for _, e := range edges {
		adj[e[0]] = append(adj[e[0]], e[1])
	}
	const unset = -1
	index, low, comp := make([]int, n), make([]int, n), make([]int, n)
	onStack := make([]bool, n)
	for i := range index {
		index[i], comp[i] = unset, unset
	}
	var stack []int
	nextIndex, nextComp := 0, 0
	type frame struct{ v, pos int }
	for root := range n {
		if index[root] != unset {
			continue
		}
		call := []frame{{root, 0}}
		for len(call) > 0 {
			top := &call[len(call)-1]
			v := top.v
			if top.pos == 0 && index[v] == unset {
				index[v], low[v] = nextIndex, nextIndex
				nextIndex++
				stack = append(stack, v)
				onStack[v] = true
			}
			if top.pos < len(adj[v]) {
				w := adj[v][top.pos]
				top.pos++
				if index[w] == unset {
					call = append(call, frame{w, 0})
				} else if onStack[w] {
					low[v] = min(low[v], index[w])
				}
				continue
			}
			call = call[:len(call)-1]
			if len(call) > 0 {
				p := call[len(call)-1].v
				low[p] = min(low[p], low[v])
			}
			if low[v] == index[v] {
				for {
					w := stack[len(stack)-1]
					stack = stack[:len(stack)-1]
					onStack[w] = false
					comp[w] = nextComp
					if w == v {
						break
					}
				}
				nextComp++
			}
		}
	}
	return comp
}

// Layout は段に並べる。ループは1つのかたまりにし、どの線にもつながらないノードは最後に1つずつ並べる。
func Layout(g *Graph) [][]Block {
	n := len(g.Nodes)
	if n == 0 {
		return nil
	}
	ps := structural(g)
	edges := make([][2]int, len(ps))
	for i, p := range ps {
		edges[i] = [2]int{p.a, p.b}
	}
	comp := Components(n, edges)
	ncomp := slices.Max(comp) + 1
	members := make([][]int, ncomp)
	for i, c := range comp {
		members[c] = append(members[c], i)
	}
	selfLoop := make([]bool, ncomp)
	succ := make([][]int, ncomp)
	indeg := make([]int, ncomp)
	touched := make([]bool, ncomp)
	for _, p := range ps {
		ca, cb := comp[p.a], comp[p.b]
		touched[ca], touched[cb] = true, true
		if p.a == p.b {
			selfLoop[ca] = true
		}
		if ca != cb && !slices.Contains(succ[ca], cb) {
			succ[ca] = append(succ[ca], cb)
			indeg[cb]++
		}
	}
	byFirst := func(a, b int) int { return members[a][0] - members[b][0] }
	// 最長経路で段を決める（Kahn の方法）。
	layer := make([]int, ncomp)
	var queue []int
	for c := range ncomp {
		if indeg[c] == 0 && touched[c] {
			queue = append(queue, c)
		}
	}
	slices.SortFunc(queue, byFirst)
	for qi := 0; qi < len(queue); qi++ {
		c := queue[qi]
		for _, d := range succ[c] {
			layer[d] = max(layer[d], layer[c]+1)
			indeg[d]--
			if indeg[d] == 0 {
				queue = append(queue, d)
			}
		}
	}
	extra := 0
	for c := range ncomp {
		if touched[c] {
			extra = max(extra, layer[c]+1)
		}
	}
	comps := make([]int, ncomp)
	for c := range comps {
		comps[c] = c
	}
	slices.SortFunc(comps, byFirst)
	for _, c := range comps {
		if !touched[c] {
			layer[c] = extra
			extra++
		}
	}
	rows := make([][]Block, slices.Max(layer)+1)
	for _, c := range comps {
		loop := len(members[c]) > 1 || selfLoop[c]
		rows[layer[c]] = append(rows[layer[c]], Block{Members: members[c], Loop: loop})
	}
	return slices.DeleteFunc(rows, func(r []Block) bool { return len(r) == 0 })
}

// LoopCount はループの周回数：メンバーのうち最も多く動いた回数。
func LoopCount(g *Graph, members []int) int {
	most := 0
	for _, i := range members {
		most = max(most, len(g.Nodes[i].Visits))
	}
	return most
}

// BackEdges はループの中で「戻る」線（並びで後ろのメンバーから前のメンバーへ）。
func BackEdges(g *Graph, members []int) [][2]int {
	var out [][2]int
	for _, e := range g.Edges {
		if e.Kind == Reply {
			continue
		}
		a, b := slices.Index(members, e.From), slices.Index(members, e.To)
		if a >= 0 && b >= 0 && a >= b {
			p := [2]int{e.From, e.To}
			if len(out) == 0 || out[len(out)-1] != p {
				out = append(out, p)
			}
		}
	}
	return out
}

func modelFor(role defs.Role, stepModel string, d *defs.Defs) string {
	if stepModel != "" {
		return stepModel
	}
	if role.Kind == defs.Agent {
		if a := d.Agent(role.Name); a != nil {
			return a.Model
		}
	}
	return ""
}

// FromSkill はスキル1つをグラフにする。手順があればプレイブック、なければスキルの説明だけの1ノード。
func FromSkill(s *defs.SkillDef, d *defs.Defs) *Graph {
	g := New("skill:"+s.Name, s.Name)
	g.Subtitle = s.Path
	g.Warnings = slices.Clone(s.Warnings)
	if !s.Playbook {
		n := NewNode(s.Name, s.Name, defs.Role{Kind: defs.Other, Name: "スキル"})
		n.Does = s.Description
		n.Defined = true
		n.Info = "cockpit.steps を書くと手順を表示できます"
		g.Add(n)
		return g
	}
	for _, st := range s.Steps {
		n := NewNode(st.ID, st.ID, st.By)
		n.Does = st.Does
		n.Model = modelFor(st.By, st.Model, d)
		n.Next = slices.Clone(st.Next)
		n.Defined = true
		if st.By.Kind == defs.Agent && d.Agent(st.By.Name) == nil {
			n.Notes = append(n.Notes, fmt.Sprintf("エージェント `%s` の定義が見つかりません", st.By.Name))
		}
		g.Add(n)
	}
	for i, st := range s.Steps {
		for _, next := range st.Next {
			if next == defs.Done {
				continue
			}
			if j := g.Find(next); j >= 0 {
				g.Link(i, j, Planned)
			}
		}
	}
	return g
}

// AgentCatalog はエージェント定義の一覧。線はなく、1段に1つずつ並ぶ。
func AgentCatalog(d *defs.Defs) *Graph {
	g := New("agents", "エージェント")
	g.Subtitle = fmt.Sprintf("%d 件", len(d.Agents))
	for _, a := range d.Agents {
		n := NewNode(a.Name, a.Name, defs.Role{Kind: defs.Agent, Name: a.Name})
		n.Does = a.Description
		n.Model = a.Model
		n.Defined = true
		if len(a.Tools) > 0 {
			n.Info = "ツール: " + strings.Join(a.Tools, ", ")
		}
		g.Add(n)
	}
	return g
}

// Definitions は SIM に並べるグラフ：手順のあるスキル、手順のないスキル、エージェント一覧の順。
// home が空でなければ、パスの先頭をホームにして短く見せる。
func Definitions(d *defs.Defs, home string) []*Graph {
	var playbooks, plain []*Graph
	for i := range d.Skills {
		s := &d.Skills[i]
		g := FromSkill(s, d)
		if home != "" {
			if rest, ok := strings.CutPrefix(s.Path, strings.TrimSuffix(home, "/")+"/"); ok {
				g.Subtitle = "~/" + rest
			}
		}
		if s.Playbook {
			playbooks = append(playbooks, g)
		} else {
			plain = append(plain, g)
		}
	}
	playbooks = append(playbooks, plain...)
	if len(d.Agents) > 0 {
		playbooks = append(playbooks, AgentCatalog(d))
	}
	return playbooks
}
