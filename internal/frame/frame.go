// SPDX-License-Identifier: AGPL-3.0-only

// Package frame は画面1枚分の文字の格子。描画はすべてここに書き込み、
// 端末（ToANSI）と SVG（ToSVG）はこれを変換して出す。
package frame

import (
	"strings"
	"unicode"
)

type RGB struct{ R, G, B uint8 }

// 配色。モックと同じ暗い背景。
var (
	BG     = RGB{0x0d, 0x11, 0x17}
	Panel  = RGB{0x15, 0x1b, 0x23}
	Text   = RGB{0xe6, 0xed, 0xf3}
	Muted  = RGB{0x8b, 0x94, 0x9e}
	Dim    = RGB{0x48, 0x50, 0x5a}
	Border = RGB{0x30, 0x36, 0x3d}
	Run    = RGB{0xf5, 0xa5, 0x24}
	OK     = RGB{0x56, 0xd3, 0x64}
	NG     = RGB{0xff, 0x7b, 0x72}
	Select = RGB{0x58, 0xa6, 0xff}
	Opus   = RGB{0xff, 0xc4, 0x6b}
	Fable  = RGB{0xd2, 0xa8, 0xff}
	Sonnet = RGB{0x79, 0xc0, 0xff}
	Haiku  = RGB{0x7e, 0xe2, 0xb8}
)

type Style struct {
	FG, BG RGB
	Bold   bool
	// Pulse は実行中を表す点滅。SVG ではアニメーション、端末では明滅属性にする。
	Pulse bool
}

// Fg は既定の背景にこの文字色のスタイル。
func Fg(c RGB) Style { return Style{FG: c, BG: BG} }

func (s Style) Bolded() Style   { s.Bold = true; return s }
func (s Style) On(bg RGB) Style { s.BG = bg; return s }
func (s Style) Pulsing() Style  { s.Pulse = true; return s }

// Default は既定のスタイル。
func Default() Style { return Fg(Text) }

// Cell は1マス。Cont なら全角文字の右半分で、直前のセルが文字本体を持つ。
type Cell struct {
	Ch    rune
	Style Style
	Cont  bool
}

// CharWidth は端末での表示幅。依存を持たないため、東アジアの全角と絵文字の主な範囲だけを2として扱う。
func CharWidth(c rune) int {
	u := uint32(c)
	if u < 0x20 || (u >= 0x7f && u < 0xa0) {
		return 0
	}
	switch {
	case u >= 0x1100 && u <= 0x115F, u >= 0x2E80 && u <= 0x303E, u >= 0x3041 && u <= 0x33FF,
		u >= 0x3400 && u <= 0x4DBF, u >= 0x4E00 && u <= 0x9FFF, u >= 0xA000 && u <= 0xA4CF,
		u >= 0xAC00 && u <= 0xD7A3, u >= 0xF900 && u <= 0xFAFF, u >= 0xFE30 && u <= 0xFE4F,
		u >= 0xFF00 && u <= 0xFF60, u >= 0xFFE0 && u <= 0xFFE6, u >= 0x1F300 && u <= 0x1F64F,
		u >= 0x1F900 && u <= 0x1F9FF, u >= 0x20000 && u <= 0x3FFFD:
		return 2
	}
	return 1
}

func StrWidth(s string) int {
	w := 0
	for _, c := range s {
		w += CharWidth(c)
	}
	return w
}

// Truncate は表示幅 max に収まるよう切り詰める。切ったときは末尾を「…」にする。
func Truncate(s string, max int) string {
	if StrWidth(s) <= max {
		return s
	}
	if max <= 0 {
		return ""
	}
	var b strings.Builder
	w := 0
	for _, c := range s {
		cw := CharWidth(c)
		if w+cw > max-1 {
			break
		}
		b.WriteRune(c)
		w += cw
	}
	b.WriteRune('…')
	return b.String()
}

type Rect struct{ X, Y, W, H int }

// Inner は枠の内側。
func (r Rect) Inner() Rect {
	return Rect{r.X + 1, r.Y + 1, max(r.W-2, 0), max(r.H-2, 0)}
}

type Frame struct {
	Width, Height int
	cells         []Cell
}

func New(width, height int) *Frame {
	width, height = max(width, 0), max(height, 0)
	f := &Frame{Width: width, Height: height, cells: make([]Cell, width*height)}
	for i := range f.cells {
		f.cells[i] = Cell{Ch: ' ', Style: Default()}
	}
	return f
}

func (f *Frame) Cell(x, y int) Cell { return f.cells[y*f.Width+x] }

// Row は y 行目のセル。
func (f *Frame) Row(y int) []Cell { return f.cells[y*f.Width : (y+1)*f.Width] }

func (f *Frame) set(x, y int, c Cell) {
	if x < 0 || y < 0 || x >= f.Width || y >= f.Height {
		return
	}
	i := y*f.Width + x
	// 全角の片割れを壊すときは、相方を空白に戻す。
	switch old := f.cells[i]; {
	case old.Cont && x > 0:
		f.cells[i-1] = Cell{Ch: ' ', Style: old.Style}
	case !old.Cont && CharWidth(old.Ch) == 2 && x+1 < f.Width:
		f.cells[i+1] = Cell{Ch: ' ', Style: old.Style}
	}
	f.cells[i] = c
}

func (f *Frame) Fill(r Rect, s Style) {
	for y := r.Y; y < min(r.Y+r.H, f.Height); y++ {
		for x := r.X; x < min(r.X+r.W, f.Width); x++ {
			f.set(x, y, Cell{Ch: ' ', Style: s})
		}
	}
}

// Text は x から maxW 列までに文字列を書く。書いた幅を返す。背景は既存のものを保つ。
func (f *Frame) Text(x, y, maxW int, s string, st Style) int {
	if y < 0 || y >= f.Height || x < 0 {
		return 0
	}
	cx := x
	end := min(x+maxW, f.Width)
	for _, c := range s {
		w := CharWidth(c)
		if w == 0 {
			continue
		}
		if cx+w > end {
			break
		}
		cs := st
		cs.BG = f.Cell(cx, y).Style.BG
		f.set(cx, y, Cell{Ch: c, Style: cs})
		if w == 2 {
			f.set(cx+1, y, Cell{Style: cs, Cont: true})
		}
		cx += w
	}
	return cx - x
}

// Border は角の丸い枠。
func (f *Frame) Border(r Rect, st Style) {
	if r.W < 2 || r.H < 2 {
		return
	}
	x2, y2 := r.X+r.W-1, r.Y+r.H-1
	for x := r.X + 1; x < x2; x++ {
		f.Text(x, r.Y, 1, "─", st)
		f.Text(x, y2, 1, "─", st)
	}
	for y := r.Y + 1; y < y2; y++ {
		f.Text(r.X, y, 1, "│", st)
		f.Text(x2, y, 1, "│", st)
	}
	f.Text(r.X, r.Y, 1, "╭", st)
	f.Text(x2, r.Y, 1, "╮", st)
	f.Text(r.X, y2, 1, "╰", st)
	f.Text(x2, y2, 1, "╯", st)
}

// Plain はテキストだけを取り出す（テストで中身を確かめるため）。
func (f *Frame) Plain() string {
	var b strings.Builder
	for y := range f.Height {
		var line strings.Builder
		for _, c := range f.Row(y) {
			if !c.Cont {
				line.WriteRune(c.Ch)
			}
		}
		b.WriteString(strings.TrimRightFunc(line.String(), unicode.IsSpace))
		b.WriteByte('\n')
	}
	return b.String()
}
