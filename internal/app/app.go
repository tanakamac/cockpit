// SPDX-License-Identifier: AGPL-3.0-only

// Package app は画面の状態とキー操作。入出力を持たない純粋な状態遷移なので、そのままテストできる。
//
// 表示は2つ：
//   - LIVE：実行中のセッション。選択中のセッションへ文を送れる
//   - SIM：スキル（プレイブック）とエージェントの定義。手順の上で現在地を手で進める
package app

import (
	"slices"
	"strings"

	"github.com/tanakamac/cockpit/internal/graph"
	"github.com/tanakamac/cockpit/internal/sim"
)

type KeyKind int

const (
	KeyLeft KeyKind = iota
	KeyRight
	KeyUp
	KeyDown
	KeyEnter
	KeyEsc
	KeyBackspace
	KeyTab
	KeyChar
	KeyCtrlC
)

// Key は1つのキー入力。Kind が KeyChar のときだけ Ch を使う。
type Key struct {
	Kind KeyKind
	Ch   rune
}

// Char は文字キー。
func Char(c rune) Key { return Key{Kind: KeyChar, Ch: c} }

type View int

const (
	Live View = iota
	Sim
)

type ActionKind int

const (
	None ActionKind = iota
	// Send は Session へ Text を送る。
	Send
	Quit
)

type Action struct {
	Kind          ActionKind
	Session, Text string
}

// Lanes は横に並ぶレーンの集まり（LIVE と SIM にそれぞれ1つ）。
type Lanes struct {
	Graphs []*graph.Graph
	active string
	// selected はレーンごとの選択ノード（Graph.Order の中の位置）。
	selected map[string]int
	// Collapsed は手で縮めたレーン。
	Collapsed map[string]bool
}

func newLanes() Lanes { return Lanes{selected: map[string]int{}, Collapsed: map[string]bool{}} }

func (l *Lanes) Set(graphs []*graph.Graph) {
	l.Graphs = graphs
	if l.ActiveIndex() < 0 && len(graphs) > 0 {
		l.active = graphs[0].ID
	}
}

// ActiveIndex は選択中のレーンの位置。なければ -1。
func (l *Lanes) ActiveIndex() int {
	return slices.IndexFunc(l.Graphs, func(g *graph.Graph) bool { return g.ID == l.active })
}

func (l *Lanes) Active() *graph.Graph {
	if i := l.ActiveIndex(); i >= 0 {
		return l.Graphs[i]
	}
	return nil
}

// SelectedNode は選択中のノード番号。
func (l *Lanes) SelectedNode(g *graph.Graph) int {
	order := g.Order()
	if len(order) == 0 {
		return 0
	}
	return order[min(l.selected[g.ID], len(order)-1)]
}

func (l *Lanes) moveLane(delta int) {
	n := len(l.Graphs)
	if n == 0 {
		return
	}
	cur := max(l.ActiveIndex(), 0)
	next := ((cur+delta)%n + n) % n
	id := l.Graphs[next].ID
	delete(l.Collapsed, id)
	l.active = id
}

func (l *Lanes) moveNode(delta int) {
	g := l.Active()
	if g == nil {
		return
	}
	last := max(len(g.Order())-1, 0)
	l.selected[g.ID] = min(max(l.selected[g.ID]+delta, 0), last)
}

// selectNode はノード番号 node を選ぶ。
func (l *Lanes) selectNode(node int) {
	if g := l.Active(); g != nil {
		if pos := slices.Index(g.Order(), node); pos >= 0 {
			l.selected[g.ID] = pos
		}
	}
}

func (l *Lanes) toggleCollapseOthers() {
	var others []string
	for _, g := range l.Graphs {
		if g.ID != l.active {
			others = append(others, g.ID)
		}
	}
	if slices.ContainsFunc(others, func(id string) bool { return !l.Collapsed[id] }) {
		for _, id := range others {
			l.Collapsed[id] = true
		}
	} else {
		clear(l.Collapsed)
	}
}

type App struct {
	View View
	Live Lanes
	// SimLanes は SIM のレーン（定義そのもの。現在地は Sims に別に持つ）。
	SimLanes Lanes
	Sims     map[string]*sim.State
	// Typing なら選択中のセッションへ送る文を入力中（LIVE のみ）。中身は Input。
	Typing bool
	Input  []rune
	// Sent はセッションごとに送った文。
	Sent   map[string][]string
	Notice string
	Socket string
}

func New(socket string) *App {
	return &App{Live: newLanes(), SimLanes: newLanes(), Sims: map[string]*sim.State{}, Sent: map[string][]string{}, Socket: socket}
}

func (a *App) SetGraphs(graphs []*graph.Graph)      { a.Live.Set(graphs) }
func (a *App) SetDefinitions(graphs []*graph.Graph) { a.SimLanes.Set(graphs) }

// Lanes は今の表示のレーン。
func (a *App) Lanes() *Lanes {
	if a.View == Sim {
		return &a.SimLanes
	}
	return &a.Live
}

// Shown は画面に出すグラフ。SIM では現在地を書き込んだ写し。
func (a *App) Shown() []*graph.Graph {
	if a.View == Live {
		return a.Live.Graphs
	}
	out := make([]*graph.Graph, len(a.SimLanes.Graphs))
	for i, g := range a.SimLanes.Graphs {
		s := a.Sims[g.ID]
		if s == nil {
			s = &sim.State{}
		}
		out[i] = s.Apply(g)
	}
	return out
}

func (a *App) ActiveIndex() int                { return a.Lanes().ActiveIndex() }
func (a *App) ActiveGraph() *graph.Graph       { return a.Lanes().Active() }
func (a *App) SelectedNode(g *graph.Graph) int { return a.Lanes().SelectedNode(g) }
func (a *App) InputText() string               { return string(a.Input) }
func (a *App) simOf(g *graph.Graph) *sim.State {
	s := a.Sims[g.ID]
	if s == nil {
		s = &sim.State{}
		a.Sims[g.ID] = s
	}
	return s
}

// SimState は選択中のスキルの現在地。まだ動かしていなければ nil。
func (a *App) SimState() *sim.State {
	if g := a.SimLanes.Active(); g != nil {
		return a.Sims[g.ID]
	}
	return nil
}

// simStep は SIM で k 番目の候補へ進み、進んだ先を選択する。
func (a *App) simStep(k int) {
	g := a.SimLanes.Active()
	if g == nil {
		return
	}
	s := a.simOf(g)
	switch {
	case s.Advance(g, k):
		if cur := s.Current(); cur >= 0 {
			a.SimLanes.selectNode(cur)
		}
	case s.Finished:
		a.Notice = "最後まで進みました（⌫ で戻る、r で最初から）"
	default:
		a.Notice = "その番号の候補はありません"
	}
}

func (a *App) simUndo() {
	g := a.SimLanes.Active()
	if g == nil {
		return
	}
	if s := a.simOf(g); s.Undo() {
		if cur := s.Current(); cur >= 0 {
			a.SimLanes.selectNode(cur)
		}
	}
}

// Handle はキー1つを処理する。
func (a *App) Handle(k Key) Action {
	a.Notice = ""
	if k.Kind == KeyCtrlC {
		return Action{Kind: Quit}
	}
	if a.Typing {
		switch k.Kind {
		case KeyEsc:
			a.Typing = false
		case KeyBackspace:
			if len(a.Input) > 0 {
				a.Input = a.Input[:len(a.Input)-1]
			}
		case KeyChar:
			a.Input = append(a.Input, k.Ch)
		case KeyEnter:
			text := strings.TrimSpace(string(a.Input))
			a.Typing, a.Input = false, nil
			if g := a.Live.Active(); text != "" && g != nil {
				a.Sent[g.ID] = append(a.Sent[g.ID], text)
				return Action{Kind: Send, Session: g.ID, Text: text}
			}
		}
		return Action{}
	}
	switch {
	case k.Kind == KeyTab:
		a.View = 1 - a.View
	case k.Kind == KeyLeft:
		a.Lanes().moveLane(-1)
	case k.Kind == KeyRight:
		a.Lanes().moveLane(1)
	case k.Kind == KeyUp:
		a.Lanes().moveNode(-1)
	case k.Kind == KeyDown:
		a.Lanes().moveNode(1)
	case k == Char('c'):
		a.Lanes().toggleCollapseOthers()
	case k == Char('q'):
		return Action{Kind: Quit}
	case a.View == Live:
		if k.Kind == KeyEnter {
			if a.Live.Active() != nil {
				a.Typing, a.Input = true, nil
			} else {
				a.Notice = "送信先のセッションがありません"
			}
		}
	default: // SIM
		switch {
		case k.Kind == KeyEnter:
			a.simStep(0)
		case k.Kind == KeyChar && k.Ch >= '1' && k.Ch <= '9':
			a.simStep(int(k.Ch - '1'))
		case k.Kind == KeyBackspace:
			a.simUndo()
		case k == Char('r'):
			if g := a.SimLanes.Active(); g != nil {
				delete(a.Sims, g.ID)
			}
		}
	}
	return Action{}
}
