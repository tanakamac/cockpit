// SPDX-License-Identifier: AGPL-3.0-only

package frame

import (
	"fmt"
	"strings"
)

func sgr(b *strings.Builder, st Style) {
	fmt.Fprintf(b, "\x1b[0;38;2;%d;%d;%d;48;2;%d;%d;%d", st.FG.R, st.FG.G, st.FG.B, st.BG.R, st.BG.G, st.BG.B)
	if st.Bold {
		b.WriteString(";1")
	}
	if st.Pulse {
		// 明滅は端末によって無視されるが、色だけでも実行中だと分かる。
		b.WriteString(";5")
	}
	b.WriteByte('m')
}

// ToANSI は画面全体を描き直す文字列（24ビットカラー）。
// 行ごとにカーソルを置くので、全角の幅の解釈違いが次の行へ波及しない。
func (f *Frame) ToANSI() string {
	var b strings.Builder
	b.Grow(f.Width * f.Height * 4)
	var cur *Style
	for y := range f.Height {
		fmt.Fprintf(&b, "\x1b[%d;1H", y+1)
		for _, c := range f.Row(y) {
			if c.Cont {
				continue
			}
			if cur == nil || *cur != c.Style {
				sgr(&b, c.Style)
				st := c.Style
				cur = &st
			}
			b.WriteRune(c.Ch)
		}
	}
	b.WriteString("\x1b[0m")
	return b.String()
}
