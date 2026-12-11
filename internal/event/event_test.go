// SPDX-License-Identifier: AGPL-3.0-only

package event

import (
	"math/rand/v2"
	"strings"
	"testing"
)

func mustParse(t *testing.T, src string) Envelope {
	t.Helper()
	e, err := Parse([]byte(src))
	if err != nil {
		t.Fatalf("Parse(%s): %v", src, err)
	}
	return e
}

func TestParsesEachKind(t *testing.T) {
	e := mustParse(t, `{"session":{"id":"s1","cwd":"/w"},"event":{"kind":"agent.spawn","agentId":"a123456789","agentType":"Explore","description":"調査","model":"haiku"}}`)
	if e.SessionID != "s1" || e.Cwd != "/w" {
		t.Fatalf("session = %q %q", e.SessionID, e.Cwd)
	}
	if got, want := e.Event.Describe(), "main → サブエージェント起動 Explore (haiku) [a1234567] 「調査」"; got != want {
		t.Errorf("got %q want %q", got, want)
	}

	e = mustParse(t, `{"session":{"id":"s1"},"event":{"kind":"tool.done","agentId":"a1","tool":"Bash","callId":"c","ok":false}}`)
	if got := e.Event.Describe(); got != "agent:a1 ✕ Bash" {
		t.Errorf("got %q", got)
	}

	e = mustParse(t, `{"session":{"id":"s1"},"event":{"kind":"turn.complete","reason":"answer","durationMs":1500}}`)
	if e.Event != (TurnComplete{Reason: "answer", DurationMs: 1500}) {
		t.Errorf("got %#v", e.Event)
	}

	e = mustParse(t, `{"session":{"id":"s1"},"event":{"kind":"session.start","interactive":true}}`)
	if got := e.Event.Describe(); got != "セッション開始" {
		t.Errorf("got %q", got)
	}
}

func TestRejectsIncompleteEnvelopes(t *testing.T) {
	for _, src := range []string{
		`{"event":{"kind":"session.end"}}`,
		`{"session":{"id":""},"event":{"kind":"session.end"}}`,
		`{"session":{"id":"s"},"event":{"kind":"nope"}}`,
		`{"session":{"id":"s"},"event":{"kind":"tool.done","tool":"Bash","callId":"c"}}`,
		`{"session":{"id":"s"},"event":{"kind":"turn.complete","durationMs":"x","reason":"r"}}`,
		`[1,2]`,
		``,
	} {
		if _, err := Parse([]byte(src)); err == nil {
			t.Errorf("accepted %s", src)
		}
	}
}

func TestRejectsDeepNesting(t *testing.T) {
	deep := `{"session":{"id":"s"},"event":{"kind":"session.end","x":` + strings.Repeat("[", MaxDepth) + strings.Repeat("]", MaxDepth) + `}}`
	if _, err := Parse([]byte(deep)); err == nil {
		t.Error("accepted deep JSON")
	}
	ok := `{"session":{"id":"s"},"event":{"kind":"session.end","x":"` + strings.Repeat("[", 1000) + `"}}`
	if _, err := Parse([]byte(ok)); err != nil {
		t.Errorf("brackets inside strings count: %v", err)
	}
}

func TestNegativeOrHugeDurationsAreClamped(t *testing.T) {
	e := mustParse(t, `{"session":{"id":"s"},"event":{"kind":"turn.complete","reason":"r","durationMs":-5}}`)
	if e.Event.(TurnComplete).DurationMs != 0 {
		t.Error("negative duration")
	}
	e = mustParse(t, `{"session":{"id":"s"},"event":{"kind":"turn.complete","reason":"r","durationMs":1e300}}`)
	if e.Event.(TurnComplete).DurationMs == 0 {
		t.Error("huge duration")
	}
}

// 壊れた入力でパニックしないこと。
func TestGarbageDoesNotPanic(t *testing.T) {
	r := rand.New(rand.NewPCG(1, 2))
	alphabet := []byte(`{}[]":,0123456789.eE-+ \ntruefalsnu"kindsession` + "\xff\x00")
	base := []byte(`{"session":{"id":"s"},"event":{"kind":"tool.done","tool":"T","callId":"c","ok":true}}`)
	for range 20000 {
		b := append([]byte(nil), base...)
		for range 1 + r.IntN(6) {
			b[r.IntN(len(b))] = alphabet[r.IntN(len(alphabet))]
		}
		_, _ = Parse(b[:r.IntN(len(b)+1)])
	}
}

func TestShortensIDsOnCharBoundaries(t *testing.T) {
	if Short("abcdefghijk") != "abcdefgh" || Short("あいう") != "あいう" || Short("あいうえおかきくけこ") != "あいうえおかきく" {
		t.Error("Short")
	}
}
