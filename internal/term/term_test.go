// SPDX-License-Identifier: AGPL-3.0-only

package term

import (
	"slices"
	"testing"

	"github.com/tanakamac/cockpit/internal/app"
)

func k(kind app.KeyKind) app.Key { return app.Key{Kind: kind} }

func TestParsesArrowsEnterAndText(t *testing.T) {
	keys, used := ParseKeys([]byte("\x1b[A\x1b[B\x1bOC\x1b[1;5Da\r\x7f"))
	want := []app.Key{k(app.KeyUp), k(app.KeyDown), k(app.KeyRight), k(app.KeyLeft), app.Char('a'), k(app.KeyEnter), k(app.KeyBackspace)}
	if !slices.Equal(keys, want) || used != 18 {
		t.Errorf("%v %d", keys, used)
	}
}

func TestParsesUTF8AndKeepsPartialSequences(t *testing.T) {
	b := []byte("あい")
	if keys, used := ParseKeys(b[:4]); !slices.Equal(keys, []app.Key{app.Char('あ')}) || used != 3 {
		t.Errorf("%v %d", keys, used)
	}
	if keys, used := ParseKeys([]byte("x\x1b[")); !slices.Equal(keys, []app.Key{app.Char('x')}) || used != 1 {
		t.Errorf("%v %d", keys, used)
	}
}

func TestLoneEscapeAndCtrlC(t *testing.T) {
	for in, want := range map[string][]app.Key{
		"\x1b":  {k(app.KeyEsc)},
		"\x03":  {k(app.KeyCtrlC)},
		"\t":    {k(app.KeyTab)},
		"\x1bx": {k(app.KeyEsc), app.Char('x')},
		"\xff":  nil,
	} {
		if got, _ := ParseKeys([]byte(in)); !slices.Equal(got, want) {
			t.Errorf("%q: %v", in, got)
		}
	}
}
