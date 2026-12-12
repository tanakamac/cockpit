// SPDX-License-Identifier: AGPL-3.0-only

package frame

import (
	"strings"
	"testing"
)

func TestMeasuresWidths(t *testing.T) {
	if StrWidth("abc") != 3 || StrWidth("日本語") != 6 || StrWidth("✓ ◐ ↻") != 5 || StrWidth("ｱ") != 1 {
		t.Error("widths")
	}
}

func TestTruncatesByDisplayWidth(t *testing.T) {
	for _, c := range []struct {
		s    string
		max  int
		want string
	}{{"hello", 5, "hello"}, {"hello world", 6, "hello…"}, {"日本語テキスト", 7, "日本語…"}, {"abc", 0, ""}, {"abc", -3, ""}} {
		if got := Truncate(c.s, c.max); got != c.want {
			t.Errorf("Truncate(%q, %d) = %q", c.s, c.max, got)
		}
	}
}

func TestWritesWideTextAndClips(t *testing.T) {
	f := New(6, 1)
	if w := f.Text(0, 0, 6, "aあいう", Default()); w != 5 {
		t.Error(w)
	}
	if f.Plain() != "aあい\n" || !f.Cell(2, 0).Cont {
		t.Errorf("%q", f.Plain())
	}
}

func TestOverwritingHalfAWideCharClearsTheOtherHalf(t *testing.T) {
	f := New(4, 1)
	f.Text(0, 0, 4, "あい", Default())
	f.Text(1, 0, 1, "x", Default())
	if f.Plain() != " xい\n" {
		t.Errorf("%q", f.Plain())
	}
}

func TestDrawsABorder(t *testing.T) {
	f := New(4, 3)
	f.Border(Rect{0, 0, 4, 3}, Default())
	if f.Plain() != "╭──╮\n│  │\n╰──╯\n" {
		t.Errorf("%q", f.Plain())
	}
}

func TestOutOfRangeWritesAreIgnored(t *testing.T) {
	f := New(2, 2)
	f.Text(5, 5, 3, "x", Default())
	f.Text(-1, 0, 3, "x", Default())
	f.Fill(Rect{1, 1, 10, 10}, Default())
	f.Border(Rect{1, 1, 10, 10}, Default())
	New(-1, 3)
}

func TestEmitsPositionsColoursAndTextOncePerStyleChange(t *testing.T) {
	f := New(4, 2)
	f.Text(0, 0, 4, "日x", Fg(OK).Bolded())
	s := f.ToANSI()
	if !strings.HasPrefix(s, "\x1b[1;1H\x1b[0;38;2;86;211;100;48;2;13;17;23;1m日x") ||
		!strings.Contains(s, "\x1b[2;1H") || !strings.HasSuffix(s, "\x1b[0m") || strings.Count(s, "日") != 1 {
		t.Errorf("%q", s)
	}
}

func TestWritesTextRunsWithPositionsAndStyles(t *testing.T) {
	f := New(12, 2)
	f.Text(0, 0, 12, "ab<", Fg(OK).Bolded())
	f.Text(4, 0, 12, "日本", Fg(Run).Pulsing())
	svg := f.ToSVG()
	for _, want := range []string{"<svg ", `font-weight="700"`, ">ab&lt;</text>",
		// 全角は1文字ずつ、2列分の幅で置く。
		`textLength="18.0" lengthAdjust="spacingAndGlyphs">日</text>`, `class="p"`} {
		if !strings.Contains(svg, want) {
			t.Errorf("missing %s", want)
		}
	}
	if !strings.HasSuffix(strings.TrimSpace(svg), "</svg>") {
		t.Error("end")
	}
}

func TestDrawsBoxCharactersAsLines(t *testing.T) {
	f := New(3, 3)
	f.Border(Rect{0, 0, 3, 3}, Fg(Border))
	svg := f.ToSVG()
	if strings.Count(svg, "<path ") != 8 || strings.Contains(svg, "─</text>") {
		t.Error(svg)
	}
}

func TestPaintsNonDefaultBackgrounds(t *testing.T) {
	f := New(4, 1)
	f.Fill(Rect{1, 0, 2, 1}, Fg(Text).On(Panel))
	if !strings.Contains(f.ToSVG(), `width="18" height="19" fill="`+hex(Panel)+`"`) {
		t.Error("background")
	}
}
