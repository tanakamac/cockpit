// SPDX-License-Identifier: AGPL-3.0-only

package frame

import (
	"fmt"
	"strconv"
	"strings"
)

// SVG の寸法：1列の幅、1行の高さ、文字の大きさ、余白。
const (
	cw   = 9.0
	lh   = 19.0
	font = 15.0
	pad  = 12.0
)

func hex(c RGB) string { return fmt.Sprintf("#%02x%02x%02x", c.R, c.G, c.B) }

// num は数値を最短の形で書く（12.0 は "12"）。
func num(f float64) string { return strconv.FormatFloat(f, 'f', -1, 64) }

var escaper = strings.NewReplacer("&", "&amp;", "<", "&lt;", ">", "&gt;", `"`, "&quot;")

// boxPath は罫線の文字を線にする。フォントによって行の間に隙間ができるので、文字ではなく線で描く。
func boxPath(c rune, x, y float64) (string, bool) {
	l, r, cx := x, x+cw, x+cw/2
	t, b, cy := y, y+lh, y+lh/2
	const rad = 4.0
	switch c {
	case '─':
		return fmt.Sprintf("M%s %sH%s", num(l), num(cy), num(r)), true
	case '│':
		return fmt.Sprintf("M%s %sV%s", num(cx), num(t), num(b)), true
	case '╭':
		return fmt.Sprintf("M%s %sH%sQ%s %s %s %sV%s", num(r), num(cy), num(cx+rad), num(cx), num(cy), num(cx), num(cy+rad), num(b)), true
	case '╮':
		return fmt.Sprintf("M%s %sH%sQ%s %s %s %sV%s", num(l), num(cy), num(cx-rad), num(cx), num(cy), num(cx), num(cy+rad), num(b)), true
	case '╰':
		return fmt.Sprintf("M%s %sH%sQ%s %s %s %sV%s", num(r), num(cy), num(cx+rad), num(cx), num(cy), num(cx), num(cy-rad), num(t)), true
	case '╯':
		return fmt.Sprintf("M%s %sH%sQ%s %s %s %sV%s", num(l), num(cy), num(cx-rad), num(cx), num(cy), num(cx), num(cy-rad), num(t)), true
	}
	return "", false
}

// run は同じ見た目で続く文字のかたまり。全角文字は位置がずれないよう1文字ずつにする。
type run struct {
	col, cols int
	text      []rune
	style     Style
	narrow    bool
}

func runs(row []Cell) []run {
	var out []run
	for x, c := range row {
		if c.Cont {
			continue
		}
		if _, box := boxPath(c.Ch, 0, 0); box {
			continue
		}
		w := CharWidth(c.Ch)
		if n := len(out); n > 0 && w == 1 && out[n-1].narrow && out[n-1].style == c.Style && out[n-1].col+out[n-1].cols == x {
			out[n-1].text = append(out[n-1].text, c.Ch)
			out[n-1].cols++
			continue
		}
		out = append(out, run{col: x, cols: max(w, 1), text: []rune{c.Ch}, style: c.Style, narrow: w == 1})
	}
	return out
}

// ToSVG は PR やドキュメントで画面を見せるための SVG。実行中の点滅はアニメーションで再現する。
func (f *Frame) ToSVG() string {
	width := num(float64(f.Width)*cw + pad*2)
	height := num(float64(f.Height)*lh + pad*2)
	var s strings.Builder
	fmt.Fprintf(&s, `<svg xmlns="http://www.w3.org/2000/svg" width="%s" height="%s" viewBox="0 0 %s %s" role="img" aria-label="cockpit の画面">`, width, height, width, height)
	s.WriteString(`<style>@keyframes p{50%{opacity:.35}}.p{animation:p 1.2s ease-in-out infinite}text{font-family:"JetBrains Mono",Menlo,Consolas,"Noto Sans Mono CJK JP","Hiragino Sans",monospace;white-space:pre}</style>`)
	bg := RGB{}
	if len(f.cells) > 0 {
		bg = f.cells[0].Style.BG
	}
	fmt.Fprintf(&s, `<rect width="100%%" height="100%%" rx="8" fill="%s"/>`, hex(bg))
	for y := range f.Height {
		row := f.Row(y)
		ty := pad + float64(y)*lh
		// 背景：既定の背景と違う所だけ塗る。
		for x := 0; x < len(row); {
			b, start := row[x].Style.BG, x
			for x < len(row) && row[x].Style.BG == b {
				x++
			}
			if b != bg {
				fmt.Fprintf(&s, `<rect x="%s" y="%s" width="%s" height="%s" fill="%s"/>`,
					num(pad+float64(start)*cw), num(ty), num(float64(x-start)*cw), num(lh), hex(b))
			}
		}
		for x, c := range row {
			if c.Cont {
				continue
			}
			if d, ok := boxPath(c.Ch, pad+float64(x)*cw, ty); ok {
				stroke, class := "1.1", ""
				if c.Style.Bold {
					stroke = "1.6"
				}
				if c.Style.Pulse {
					class = ` class="p"`
				}
				fmt.Fprintf(&s, `<path d="%s" fill="none" stroke="%s" stroke-width="%s"%s/>`, d, hex(c.Style.FG), stroke, class)
			}
		}
		for _, r := range runs(row) {
			text := string(r.text)
			if strings.TrimSpace(text) == "" {
				continue
			}
			weight, class := "", ""
			if r.style.Bold {
				weight = ` font-weight="700"`
			}
			if r.style.Pulse {
				class = ` class="p"`
			}
			fmt.Fprintf(&s, `<text x="%.1f" y="%.1f" font-size="%s" fill="%s"%s%s textLength="%.1f" lengthAdjust="spacingAndGlyphs">%s</text>`,
				pad+float64(r.col)*cw, ty+lh*0.76, num(font), hex(r.style.FG), weight, class, float64(r.cols)*cw, escaper.Replace(text))
		}
	}
	s.WriteString("</svg>\n")
	return s.String()
}
