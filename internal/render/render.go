// SPDX-License-Identifier: AGPL-3.0-only

// Package render は画面の状態から1枚のフレームを描く純粋関数。端末にも SVG にもこの結果を使う。
package render

import (
	"fmt"
	"slices"
	"strings"

	"github.com/tanakamac/cockpit/internal/app"
	"github.com/tanakamac/cockpit/internal/defs"
	F "github.com/tanakamac/cockpit/internal/frame"
	"github.com/tanakamac/cockpit/internal/graph"
	"github.com/tanakamac/cockpit/internal/sim"
)

const (
	gap        = 1
	collapsedW = 4
	normalW    = 34
	activeMinW = 48
	bottomH    = 6
	nodeMinW   = 18
	// nodeH はノードの箱の高さ（枠を含む）。
	nodeH = 7
	// moreW は並べきれないノードの数「+N」の幅。
	moreW = 4
)

// ctx は描画の文脈：どちらの表示か、いまの時刻。
type ctx struct {
	view app.View
	now  uint64
}

// Render は画面全体を描く。
func Render(a *app.App, nowMs uint64, width, height int) *F.Frame {
	cx := ctx{view: a.View, now: nowMs}
	graphs := a.Shown()
	f := F.New(width, height)
	if width < 20 || height < 10 {
		f.Text(0, 0, width, "画面が小さすぎます", F.Fg(F.Muted))
		return f
	}
	header(f, a, graphs)
	main := F.Rect{X: 1, Y: 2, W: width - 2, H: height - 3 - bottomH}
	if len(graphs) == 0 {
		empty(f, main, a)
	} else {
		lanes(f, a, graphs, main, cx)
	}
	var active *graph.Graph
	if i := a.ActiveIndex(); i >= 0 && i < len(graphs) {
		active = graphs[i]
	}
	bottom(f, a, active, F.Rect{X: 1, Y: height - bottomH - 1, W: width - 2, H: bottomH}, cx)
	return f
}

func stateStyle(s graph.State) (string, F.Style) {
	switch s {
	case graph.Running:
		return "◐", F.Fg(F.Run).Pulsing()
	case graph.Done:
		return "✓", F.Fg(F.OK)
	case graph.Failed:
		return "✕", F.Fg(F.NG)
	}
	return "○", F.Fg(F.Dim)
}

func stateText(view app.View, s graph.State) string {
	if s == graph.Failed {
		return "NG"
	}
	live := map[graph.State]string{graph.Idle: "未実行", graph.Running: "実行中", graph.Done: "完了"}
	simv := map[graph.State]string{graph.Idle: "未到達", graph.Running: "現在地", graph.Done: "通過"}
	if view == app.Sim {
		return simv[s]
	}
	return live[s]
}

func clock(ms uint64) string {
	s := ms / 1000
	return fmt.Sprintf("%d:%02d", s/60, s%60)
}

func isDigits(s string) bool {
	for _, c := range s {
		if c < '0' || c > '9' {
			return false
		}
	}
	return true
}

// ModelBadge はモデル名から、表示名と色。
func ModelBadge(model string) (string, F.RGB) {
	lower := strings.ToLower(model)
	for _, m := range []struct {
		key, name string
		color     F.RGB
	}{{"opus", "Opus", F.Opus}, {"fable", "Fable", F.Fable}, {"mythos", "Mythos", F.Fable}, {"sonnet", "Sonnet", F.Sonnet}, {"haiku", "Haiku", F.Haiku}} {
		_, rest, found := strings.Cut(lower, m.key)
		if !found {
			continue
		}
		// claude-sonnet-5-5 → Sonnet 5.5
		if next := strings.Index(rest, m.key); next >= 0 {
			rest = rest[:next]
		}
		var version []string
		for _, p := range strings.FieldsFunc(rest, func(r rune) bool { return r == '-' || r == '.' }) {
			if isDigits(p) && len(version) < 2 {
				version = append(version, p)
			}
		}
		if len(version) == 0 {
			return m.name, m.color
		}
		return m.name + " " + strings.Join(version, "."), m.color
	}
	return F.Truncate(model, 12), F.Muted
}

func header(f *F.Frame, a *app.App, graphs []*graph.Graph) {
	x := 1
	x += f.Text(x, 0, 10, "cockpit", F.Fg(F.Text).Bolded())
	x++
	badge, color := " LIVE ", F.Run
	if a.View == app.Sim {
		badge, color = " SIM ", F.Select
	}
	bw := F.StrWidth(badge)
	f.Fill(F.Rect{X: x, Y: 0, W: bw, H: 1}, F.Fg(F.BG).On(color))
	x += f.Text(x, 0, bw, badge, F.Fg(F.BG).Bolded()) + 1
	var summary string
	if a.View == app.Live {
		running := 0
		for _, g := range graphs {
			if !g.Ended && g.State() == graph.Running {
				running++
			}
		}
		summary = fmt.Sprintf("セッション %d · 実行中 %d · Tab で SIM へ", len(graphs), running)
	} else {
		playbooks := 0
		for _, g := range graphs {
			if strings.HasPrefix(g.ID, "skill:") && len(g.Edges) > 0 {
				playbooks++
			}
		}
		summary = fmt.Sprintf("定義 %d · 手順のあるスキル %d · Tab で LIVE へ", len(graphs), playbooks)
	}
	f.Text(x, 0, 70, summary, F.Fg(F.Muted))
	x = max(f.Width-43, 0)
	for _, m := range []struct {
		name  string
		color F.RGB
	}{{"Opus", F.Opus}, {"Fable", F.Fable}, {"Sonnet", F.Sonnet}, {"Haiku", F.Haiku}} {
		x += f.Text(x, 0, 10, "■ ", F.Fg(m.color))
		x += f.Text(x, 0, 10, m.name, F.Fg(F.Muted)) + 2
	}
}

func empty(f *F.Frame, r F.Rect, a *app.App) {
	lines := []string{
		"まだセッションがありません。",
		"",
		"cockpit-bridge を入れて Claude Code を起動すると、ここに並びます：",
		"  claude --plugin-dir <cockpit>/mod/cockpit-bridge",
		"",
		"待ち受け中のソケット: " + a.Socket,
	}
	if a.View == app.Sim {
		lines = []string{
			"定義が見つかりません。",
			"",
			".claude/skills/<名前>/SKILL.md と .claude/agents/*.md を読みます",
			"（作業フォルダの .claude と ~/.claude）",
		}
	}
	top := r.Y + max(r.H-len(lines), 0)/2
	for i, line := range lines {
		st := F.Fg(F.Muted)
		if i == 0 {
			st = F.Fg(F.Text)
		}
		f.Text(r.X+max(r.W-F.StrWidth(line), 0)/2, top+i, r.W, line, st)
	}
}

func absDiff(a, b int) int {
	if a > b {
		return a - b
	}
	return b - a
}

// LaneWidths は各レーンの幅を決める。選択中が最優先で、入りきらなければ他を縮める。
func LaneWidths(n, active int, collapsed []bool, total int) []int {
	wide := make([]bool, n)
	for i := range wide {
		wide[i] = i == active || !collapsed[i]
	}
	for {
		used := gap * max(n-1, 0)
		anyWide := false
		for i := range n {
			if i == active {
				continue
			}
			if wide[i] {
				used += normalW
				anyWide = true
			} else {
				used += collapsedW
			}
		}
		if total >= used+activeMinW || !anyWide {
			out := make([]int, n)
			for i := range n {
				switch {
				case i == active:
					out[i] = max(total-used, collapsedW)
				case wide[i]:
					out[i] = normalW
				default:
					out[i] = collapsedW
				}
			}
			return out
		}
		// 選択中から最も遠いものから縮める（同じ距離なら後ろのもの）。
		far := -1
		for i := range n {
			if i != active && wide[i] && (far < 0 || absDiff(i, active) >= absDiff(far, active)) {
				far = i
			}
		}
		wide[far] = false
	}
}

func lanes(f *F.Frame, a *app.App, graphs []*graph.Graph, r F.Rect, cx ctx) {
	active := max(a.ActiveIndex(), 0)
	collapsed := make([]bool, len(graphs))
	for i, g := range graphs {
		collapsed[i] = a.Lanes().Collapsed[g.ID]
	}
	x := r.X
	for i, w := range LaneWidths(len(graphs), active, collapsed, r.W) {
		g := graphs[i]
		lane := F.Rect{X: x, Y: r.Y, W: min(w, r.X+r.W-x), H: r.H}
		if w <= collapsedW {
			collapsedLane(f, g, lane)
		} else {
			selected := -1
			if i == active {
				selected = a.SelectedNode(g)
			}
			openLane(f, g, lane, i == active, selected, cx)
		}
		x += w + gap
		if x >= r.X+r.W {
			break
		}
	}
}

func collapsedLane(f *F.Frame, g *graph.Graph, r F.Rect) {
	f.Border(r, F.Fg(F.Border))
	sym, st := stateStyle(g.State())
	f.Text(r.X+1, r.Y+1, 2, sym, st)
	// 縦書き：1行に1文字。
	y := r.Y + 3
	for _, c := range g.Title {
		if y >= r.Y+r.H-1 {
			break
		}
		f.Text(r.X+1, y, 2, string(c), F.Fg(F.Text))
		y++
	}
}

func openLane(f *F.Frame, g *graph.Graph, r F.Rect, active bool, selected int, cx ctx) {
	if active {
		f.Border(r, F.Fg(F.Select).Bolded())
	} else {
		f.Border(r, F.Fg(F.Border))
	}
	inner := r.Inner()
	sym, st := stateStyle(g.State())
	state := stateText(cx.view, g.State())
	if g.Ended {
		state = "終了"
	}
	x := inner.X + 1
	x += f.Text(x, inner.Y, 2, sym, st) + 1
	elapsed := ""
	if g.StartedMs > 0 && cx.now >= g.StartedMs {
		elapsed = clock(cx.now - g.StartedMs)
	} else if g.StartedMs > 0 {
		elapsed = clock(0)
	}
	titleW := max(inner.W-(4+F.StrWidth(elapsed)), 0)
	f.Text(x, inner.Y, titleW, F.Truncate(g.Title, titleW), F.Fg(F.Text).Bolded())
	f.Text(inner.X+inner.W-1-F.StrWidth(elapsed), inner.Y, 8, elapsed, F.Fg(F.Muted))
	sub := g.Subtitle + " · " + state
	subStyle := F.Fg(F.Muted)
	if len(g.Warnings) > 0 {
		sub = fmt.Sprintf("⚠ %d · %s", len(g.Warnings), sub)
		subStyle = F.Fg(F.NG)
	}
	f.Text(inner.X+1, inner.Y+1, inner.W-2, F.Truncate(sub, inner.W-2), subStyle)
	for xx := inner.X; xx < inner.X+inner.W; xx++ {
		f.Text(xx, inner.Y+2, 1, "─", F.Fg(F.Border))
	}
	area := F.Rect{X: inner.X + 1, Y: inner.Y + 3, W: inner.W - 2, H: max(inner.H-3, 0)}
	drawGraph(f, g, area, selected, cx)
}

func blockHeight(b graph.Block) int {
	if !b.Loop {
		return nodeH
	}
	// 上下の枠、戻り線の行、メンバーの箱とその間のつなぎ線。
	m := len(b.Members)
	return 3 + m*nodeH + max(m-1, 0)
}

func blockRunning(g *graph.Graph, b graph.Block) bool {
	return slices.ContainsFunc(b.Members, func(i int) bool { return g.Nodes[i].State() == graph.Running })
}

func drawGraph(f *F.Frame, g *graph.Graph, r F.Rect, selected int, cx ctx) {
	rows := graph.Layout(g)
	if len(rows) == 0 {
		return
	}
	heights := make([]int, len(rows))
	for i, row := range rows {
		for _, b := range row {
			heights[i] = max(heights[i], blockHeight(b))
		}
	}
	// 選択中のノード（なければ最後の段）が見えるように、上から何段とばすか決める。
	focus := len(rows) - 1
	if selected >= 0 {
		for i, row := range rows {
			if slices.ContainsFunc(row, func(b graph.Block) bool { return slices.Contains(b.Members, selected) }) {
				focus = i
				break
			}
		}
	}
	first := 0
	for first < focus {
		sum := focus - first
		for _, h := range heights[first : focus+1] {
			sum += h
		}
		if sum <= r.H {
			break
		}
		first++
	}
	y := r.Y
	if first > 0 {
		f.Text(r.X, y, r.W, fmt.Sprintf("↑ ほか %d 段", first), F.Fg(F.Muted))
		y++
	}
	for ri := first; ri < len(rows); ri++ {
		row, h := rows[ri], heights[ri]
		if y+h > r.Y+r.H {
			f.Text(r.X, max(r.Y+r.H-1, 0), r.W, fmt.Sprintf("↓ ほか %d 段", len(rows)-ri), F.Fg(F.Muted))
			break
		}
		// 最低幅を割るなら、右端に「+N」を残して並べる数を減らす。
		avail := func(shown int) int {
			if shown < len(row) {
				return max(r.W-moreW, 0)
			}
			return r.W
		}
		shown := len(row)
		for shown > 1 && (avail(shown)+gap)/shown < nodeMinW+gap {
			shown--
		}
		bw := (avail(shown)+gap)/shown - gap
		if len(row) > 1 {
			f.Text(r.X, max(y-1, 0), 12, fmt.Sprintf("並列 ×%d", len(row)), F.Fg(F.Muted))
		}
		for k, b := range row[:shown] {
			rect := F.Rect{X: r.X + k*(bw+gap), Y: y, W: bw, H: blockHeight(b)}
			if b.Loop {
				loopBlock(f, g, b.Members, rect, selected, cx)
			} else {
				node(f, &g.Nodes[b.Members[0]], rect, selected == b.Members[0], cx)
			}
		}
		if shown < len(row) {
			bx := r.X + shown*(bw+gap)
			f.Text(bx+1, y+h/2, moreW, fmt.Sprintf("+%d", len(row)-shown), F.Fg(F.Muted))
		}
		y += h
		// 次の段へのつなぎ線（線のないグラフでは引かない）。次の段が動いていれば色を付けて点滅させる。
		if ri+1 < len(rows) {
			if y < r.Y+r.H && len(g.Edges) > 0 {
				st := F.Fg(F.Border)
				if slices.ContainsFunc(rows[ri+1], func(b graph.Block) bool { return blockRunning(g, b) }) {
					st = F.Fg(F.Run).Pulsing()
				}
				f.Text(r.X+r.W/2, y, 1, "│", st)
			}
			y++
		}
	}
}

// history は周回の履歴のチップ（R1✕ R2✓ …）。入りきらなければ古いものを省く。
func history(f *F.Frame, x, y, w int, n *graph.Node) int {
	type chip struct {
		s  string
		st F.Style
	}
	chips := make([]chip, len(n.Visits))
	for i, v := range n.Visits {
		sym, st := stateStyle(v.State)
		chips[i] = chip{fmt.Sprintf("R%d%s ", i+1, sym), st}
	}
	start := 0
	for start < len(chips) {
		width := 0
		for _, c := range chips[start:] {
			width += F.StrWidth(c.s)
		}
		if start > 0 {
			width += 2
		}
		if width <= w {
			break
		}
		start++
	}
	col := x
	if start > 0 {
		col += f.Text(col, y, 2, "… ", F.Fg(F.Muted))
	}
	for _, c := range chips[start:] {
		col += f.Text(col, y, max(x+w-col, 0), c.s, c.st)
	}
	return col - x
}

func loopBlock(f *F.Frame, g *graph.Graph, members []int, r F.Rect, selected int, cx ctx) {
	frameStyle := F.Fg(F.Muted)
	if slices.ContainsFunc(members, func(i int) bool { return g.Nodes[i].State() == graph.Running }) {
		frameStyle = F.Fg(F.Run)
	}
	f.Border(r, frameStyle)
	// 見出しは上の枠線に重ねる：「 ↻ ×4  R1✕ R2✓ … 」
	count := graph.LoopCount(g, members)
	head := " ↻ ループ "
	if count > 0 {
		head = fmt.Sprintf(" ↻ ループ ×%d ", count)
	}
	x := r.X + 2
	x += f.Text(x, r.Y, max(r.W-4, 0), head, frameStyle.Bolded())
	if count > 1 {
		// 最も多く動いたメンバー（同じなら後ろのもの）。
		busiest := members[0]
		for _, i := range members {
			if len(g.Nodes[i].Visits) >= len(g.Nodes[busiest].Visits) {
				busiest = i
			}
		}
		room := max(r.X+r.W-(x+3), 0)
		used := history(f, x, r.Y, room, &g.Nodes[busiest])
		f.Text(x+used, r.Y, 1, " ", frameStyle)
	}
	innerW := max(r.W-4, 0)
	y := r.Y + 1
	for k, m := range members {
		node(f, &g.Nodes[m], F.Rect{X: r.X + 2, Y: y, W: innerW, H: nodeH}, selected == m, cx)
		y += nodeH
		if k+1 < len(members) {
			st := F.Fg(F.Border)
			if g.Nodes[members[k+1]].State() == graph.Running {
				st = F.Fg(F.Run).Pulsing()
			}
			f.Text(r.X+r.W/2, y, 1, "│", st)
			y++
		}
	}
	var back []string
	for _, e := range graph.BackEdges(g, members) {
		back = append(back, g.Nodes[e[0]].Title+" → "+g.Nodes[e[1]].Title)
	}
	line := "↺ 先頭へ戻る"
	if len(back) > 0 {
		line = "↺ 戻る: " + strings.Join(back, ", ")
	}
	f.Text(r.X+2, y, innerW, F.Truncate(line, innerW), frameStyle)
}

func roleColor(r defs.Role) F.RGB {
	switch r.Kind {
	case defs.Main:
		return F.Opus
	case defs.Agent:
		return F.Sonnet
	case defs.Harness:
		return F.OK
	case defs.Human:
		return F.Fable
	}
	return F.Muted
}

func node(f *F.Frame, n *graph.Node, r F.Rect, selected bool, cx ctx) {
	state := n.State()
	// LIVE では、まだ動いていない定義上の手順を灰色にする。
	dim := cx.view == app.Live && state == graph.Idle && n.Defined
	text := func(c F.RGB) F.Style {
		if dim {
			return F.Fg(F.Dim)
		}
		return F.Fg(c)
	}
	var border F.Style
	switch {
	case selected:
		border = F.Fg(F.Select).Bolded()
	case n.Badge != "":
		border = F.Fg(F.Select)
	case state == graph.Running:
		border = F.Fg(F.Run).Pulsing()
	case state == graph.Failed:
		border = F.Fg(F.NG)
	case state == graph.Done && cx.view == app.Sim:
		border = F.Fg(F.OK)
	default:
		border = text(F.Border)
	}
	f.Border(r, border)
	x, w, y := r.X+2, max(r.W-4, 0), r.Y+1

	// 1行目：（候補番号）名前（注意があれば ⚠）とモデル
	model, mcolor := "", F.Muted
	if n.Model != "" {
		model, mcolor = ModelBadge(n.Model)
	}
	mw := 0
	if model != "" && F.StrWidth(model)+1+6 <= w {
		mw = F.StrWidth(model)
	}
	nameW := w
	if mw > 0 {
		nameW = w - mw - 1
	}
	col := x
	if n.Badge != "" {
		col += f.Text(col, y, nameW, n.Badge+" ", F.Fg(F.Select).Bolded())
	}
	if len(n.Notes) > 0 {
		col += f.Text(col, y, 2, "⚠ ", F.Fg(F.NG))
	}
	titleW := max(nameW-(col-x), 0)
	f.Text(col, y, titleW, F.Truncate(n.Title, titleW), text(F.Text).Bolded())
	if mw > 0 {
		f.Text(x+w-mw, y, mw, model, text(mcolor))
	}
	// 2行目：役割
	f.Text(x, y+1, w, F.Truncate(n.Role.Label(), w), text(roleColor(n.Role)))
	// 3行目：やること
	does := n.Does
	if does == "" {
		does = "—"
	}
	f.Text(x, y+2, w, F.Truncate(does, w), text(F.Muted))
	// 4行目：状態（LIVE は経過時間も）と周回数
	sym, st := stateStyle(state)
	label := stateText(cx.view, state)
	waiting := n.IsMain() && state == graph.Done && cx.view == app.Live
	line := sym + " " + label
	if v := n.Current(); v != nil {
		if waiting {
			line = sym + " 待機中"
		} else if cx.view == app.Live {
			line = fmt.Sprintf("%s %s %s", sym, label, clock(v.Elapsed(cx.now)))
		}
	}
	if waiting || dim {
		st = text(F.Muted)
	}
	f.Text(x, y+3, w, line, st)
	if len(n.Visits) > 1 {
		rounds := fmt.Sprintf("↻×%d", len(n.Visits))
		rw := F.StrWidth(rounds)
		if F.StrWidth(line)+1+rw <= w {
			f.Text(x+w-rw, y+3, rw, rounds, F.Fg(F.Run).Bolded())
		}
	}
	// 5行目：この周回で実行したツール。なければ次の手順か補足。
	var tools []graph.Tool
	if v := n.Current(); v != nil {
		tools = v.Tools
	}
	switch {
	case len(tools) > 0:
		type chip struct {
			s  string
			st F.Style
		}
		var chips []chip
		used := 0
		for i := len(tools) - 1; i >= 0; i-- {
			sym, st := stateStyle(tools[i].State)
			c := sym + tools[i].Name + " "
			cw := F.StrWidth(c)
			if used+cw > w {
				break
			}
			used += cw
			chips = append(chips, chip{c, st})
		}
		col := x
		for i := len(chips) - 1; i >= 0; i-- {
			col += f.Text(col, y+4, max(x+w-col, 0), chips[i].s, chips[i].st)
		}
	case len(n.Next) > 0:
		next := make([]string, len(n.Next))
		for i, s := range n.Next {
			next[i] = s
			if s == defs.Done {
				next[i] = "完了"
			}
		}
		f.Text(x, y+4, w, F.Truncate("次 → "+strings.Join(next, ", "), w), text(F.Muted))
	case n.Info != "":
		f.Text(x, y+4, w, F.Truncate(n.Info, w), text(F.Muted))
	case n.Current() != nil && cx.view == app.Live:
		f.Text(x, y+4, w, "ツール実行なし", F.Fg(F.Dim))
	}
}

// bottom は下の詳細欄。1行目：選択ノードの要約、2行目：やること／注意、3行目：状況、4行目：入力欄か操作の説明。
func bottom(f *F.Frame, a *app.App, g *graph.Graph, r F.Rect, cx ctx) {
	if a.Typing {
		f.Border(r, F.Fg(F.Select))
	} else {
		f.Border(r, F.Fg(F.Border))
	}
	x, w := r.X+2, max(r.W-4, 0)
	l1, l2, l3, l4 := r.Y+1, r.Y+2, r.Y+3, r.Y+4
	keys := "Enter このセッションに送る · ←→ セッション · ↑↓ ノード · c 他を縮小 · Tab SIM · q 終了"
	if cx.view == app.Sim {
		keys = "Enter/1-9 進む · ⌫ 戻る · r 最初から · ←→ スキル · ↑↓ 手順 · c 他を縮小 · Tab LIVE · q 終了"
	}
	hint := keys
	if a.Notice != "" {
		hint = a.Notice
	}
	if g == nil {
		f.Text(x, l4, w, F.Truncate(hint, w), F.Fg(F.Muted))
		return
	}
	// 1行目：選択中のノード
	n := &g.Nodes[a.SelectedNode(g)]
	sym, st := stateStyle(n.State())
	col := x + f.Text(x, l1, w, "選択中 ", F.Fg(F.Muted))
	col += f.Text(col, l1, w, n.Title, F.Fg(F.Text).Bolded()) + 1
	if n.Model != "" {
		label, color := ModelBadge(n.Model)
		col += f.Text(col, l1, w, label, F.Fg(color)) + 1
	}
	col += f.Text(col, l1, w, sym, st) + 1
	state := stateText(cx.view, n.State())
	if n.IsMain() && n.State() == graph.Done && cx.view == app.Live {
		state = "待機中"
	}
	detail := state + " · " + n.Role.Label()
	if v := n.Current(); cx.view == app.Live && v != nil {
		failed := 0
		for _, t := range v.Tools {
			if t.State == graph.Failed {
				failed++
			}
		}
		rounds := ""
		if len(n.Visits) > 1 {
			rounds = fmt.Sprintf(" · %d 周目", len(n.Visits))
		}
		detail = fmt.Sprintf("%s%s · ツール %d 回（NG %d）· %s", state, rounds, len(v.Tools), failed, clock(v.Elapsed(cx.now)))
	}
	room := max(x+w-col, 0)
	f.Text(col, l1, room, F.Truncate(detail, room), F.Fg(F.Muted))
	// 2行目：注意書き、なければやること（補足付き）
	does := n.Does
	if does == "" {
		does = "—"
	}
	line, style := does, F.Fg(F.Muted)
	switch {
	case len(n.Notes) > 0:
		line, style = "⚠ "+n.Notes[0], F.Fg(F.NG)
	case n.Info != "":
		line = does + " · " + n.Info
	}
	f.Text(x, l2, w, F.Truncate(line, w), style)
	// 3行目：LIVE は周回の履歴か送った文、SIM は現在地と次の候補
	switch {
	case cx.view == app.Sim:
		simStatus(f, a, g, x, l3, w)
	case len(n.Visits) > 1:
		used := f.Text(x, l3, w, "周回 ", F.Fg(F.Muted))
		history(f, x+used, l3, max(w-used, 0), n)
	default:
		line := g.Title + " への送信はまだありません"
		if sent := a.Sent[g.ID]; len(sent) > 0 {
			line = "送信済み → " + sent[len(sent)-1]
		}
		f.Text(x, l3, w, F.Truncate(line, w), F.Fg(F.Muted))
	}
	// 4行目：入力欄、または操作の説明
	if a.Typing {
		col := x + f.Text(x, l4, 2, "› ", F.Fg(F.Select).Bolded())
		hint := "Enter 送信 · Esc 取消"
		room := max(w-(F.StrWidth(hint)+4), 0)
		col += f.Text(col, l4, room, tail(a.InputText(), room), F.Fg(F.Text))
		f.Text(col, l4, 1, "▏", F.Fg(F.Select).Pulsing())
		f.Text(x+w-F.StrWidth(hint), l4, w, hint, F.Fg(F.Muted))
	} else {
		f.Text(x, l4, w, F.Truncate(hint, w), F.Fg(F.Muted))
	}
}

// simStatus は SIM の状況：「現在地 → 次の候補」。
func simStatus(f *F.Frame, a *app.App, g *graph.Graph, x, y, w int) {
	if len(g.Edges) == 0 && !slices.ContainsFunc(g.Nodes, func(n graph.Node) bool { return len(n.Next) > 0 }) {
		line, st := "手順の流れはありません", F.Fg(F.Muted)
		if len(g.Warnings) > 0 {
			line, st = "⚠ "+strings.Join(g.Warnings, " / "), F.Fg(F.NG)
		}
		f.Text(x, y, w, F.Truncate(line, w), st)
		return
	}
	state := &sim.State{}
	if s := a.SimState(); s != nil {
		state = s
	}
	def := a.ActiveGraph()
	if def == nil {
		def = g
	}
	col := x
	here := "開始前"
	switch cur := state.Current(); {
	case state.Finished:
		here = "完了まで到達"
	case cur >= 0:
		here = "現在地 " + def.Nodes[cur].Title
	}
	col += f.Text(col, y, w, here, F.Fg(F.Run).Bolded())
	if cands := state.Candidates(def); len(cands) > 0 {
		col += f.Text(col, y, max(x+w-col, 0), "  次: ", F.Fg(F.Muted))
		for k, t := range cands {
			name := "完了"
			if t != sim.Done {
				name = def.Nodes[t].Title
			}
			col += f.Text(col, y, max(x+w-col, 0), fmt.Sprintf("[%d] %s  ", k+1, name), F.Fg(F.Select))
		}
	}
	if steps := len(state.Path); steps > 0 {
		t := fmt.Sprintf("%d 手目", steps)
		tw := F.StrWidth(t)
		if col+tw+1 < x+w {
			f.Text(x+w-tw, y, tw, t, F.Fg(F.Muted))
		}
	}
}

// tail は入力中の文が長いときに末尾を見せる。
func tail(s string, max int) string {
	r := []rune(s)
	w, i := 0, len(r)
	for i > 0 {
		cw := F.CharWidth(r[i-1])
		if w+cw > max {
			break
		}
		w += cw
		i--
	}
	return string(r[i:])
}
