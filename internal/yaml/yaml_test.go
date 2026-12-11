// SPDX-License-Identifier: AGPL-3.0-only

package yaml

import (
	"encoding/json"
	"errors"
	"math/rand/v2"
	"strings"
	"testing"
)

// toJSON は順序を保ったまま JSON にする（比べやすくするため）。
func toJSON(v any) string {
	switch v := v.(type) {
	case Object:
		parts := make([]string, len(v))
		for i, f := range v {
			parts[i] = marshal(f.Key) + ":" + toJSON(f.Value)
		}
		return "{" + strings.Join(parts, ",") + "}"
	case []any:
		parts := make([]string, len(v))
		for i, x := range v {
			parts[i] = toJSON(x)
		}
		return "[" + strings.Join(parts, ",") + "]"
	case float64:
		return FormatNumber(v)
	default:
		return marshal(v)
	}
}

func marshal(v any) string {
	var sb strings.Builder
	enc := json.NewEncoder(&sb)
	enc.SetEscapeHTML(false)
	enc.Encode(v)
	return strings.TrimSuffix(sb.String(), "\n")
}

func y(t *testing.T, src string) string {
	t.Helper()
	v, err := Parse(src)
	if err != nil {
		t.Fatalf("Parse(%q): %v", src, err)
	}
	return toJSON(v)
}

func eq(t *testing.T, got, want string) {
	t.Helper()
	if got != want {
		t.Errorf("\n got %s\nwant %s", got, want)
	}
}

func TestReadsATypicalAgentFrontmatter(t *testing.T) {
	eq(t, y(t, "name: reviewer\ndescription: 差分を読んで指摘する # コメント\nmodel: claude-fable-5-2\ntools: Read, Grep\n"),
		`{"name":"reviewer","description":"差分を読んで指摘する","model":"claude-fable-5-2","tools":"Read, Grep"}`)
}

func TestReadsNestedMappingsAndSequencesOfMappings(t *testing.T) {
	src := `cockpit:
  steps:
    - id: plan
      by: main
      next: [implement]
    - id: implement
      by: agent:implementer
      does: "実装する: 小さく"
      next:
        - review
        - done
`
	eq(t, y(t, src), `{"cockpit":{"steps":[{"id":"plan","by":"main","next":["implement"]},{"id":"implement","by":"agent:implementer","does":"実装する: 小さく","next":["review","done"]}]}}`)
}

func TestReadsSequencesAtTheSameIndentAsTheirKey(t *testing.T) {
	eq(t, y(t, "tools:\n- Read\n- Grep\nmodel: x\n"), `{"tools":["Read","Grep"],"model":"x"}`)
}

func TestReadsFlowMappingsAndScalars(t *testing.T) {
	eq(t, y(t, "a: {x: 1, y: [true, null, 'it''s'], z: \"q, r\"}\nb: -2.5\nc: ~\nd: 'x: y'\n"),
		`{"a":{"x":1,"y":[true,null,"it's"],"z":"q, r"},"b":-2.5,"c":null,"d":"x: y"}`)
}

func TestReadsBlockScalars(t *testing.T) {
	v, err := Parse("lit: |\n  one\n  two\n\nfold: >-\n  a\n  b\n\n  c\nafter: 1\n")
	if err != nil {
		t.Fatal(err)
	}
	o := v.(Object)
	lit, _ := o.Get("lit")
	fold, _ := o.Get("fold")
	after, _ := o.Get("after")
	if lit != "one\ntwo\n" || fold != "a b\nc" || after != 1.0 {
		t.Errorf("%q %q %v", lit, fold, after)
	}
	v, _ = Parse("keep: |+\n  x\n\n\nnext: 1\n")
	keep, _ := v.(Object).Get("keep")
	eq(t, keep.(string), "x\n\n\n")
}

func TestEmptyValuesAndDocuments(t *testing.T) {
	eq(t, y(t, "a:\nb: 2\n"), `{"a":null,"b":2}`)
	eq(t, y(t, ""), "{}")
	eq(t, y(t, "# only a comment\n"), "{}")
	eq(t, y(t, "- \n- a\n"), `[null,"a"]`)
}

func errLine(err error) int {
	var e *Error
	if errors.As(err, &e) {
		return e.Line
	}
	return -1
}

func TestReportsErrorsWithLineNumbers(t *testing.T) {
	if _, err := Parse("a: 1\n  b: 2\n"); errLine(err) != 2 {
		t.Errorf("indent: %v", err)
	}
	if _, err := Parse("a: 1\na: 2\n"); errLine(err) != 2 {
		t.Errorf("dup: %v", err)
	}
	for _, src := range []string{"a: &x 1\n", "a: [1, 2\n", "just text\n", "a:\n\tb: 1\n", "a: \"x\n"} {
		if _, err := Parse(src); err == nil {
			t.Errorf("accepted %q", src)
		}
	}
}

func TestEnforcesSizeAndDepthLimits(t *testing.T) {
	if _, err := Parse(strings.Repeat("a", MaxBytes+1)); err == nil {
		t.Error("size")
	}
	deepFlow := "a: " + strings.Repeat("[", MaxDepth+1) + strings.Repeat("]", MaxDepth+1)
	if _, err := Parse(deepFlow); err == nil || !strings.Contains(err.Error(), "深すぎ") {
		t.Errorf("flow depth: %v", err)
	}
	var deep, ok strings.Builder
	for i := range MaxDepth + 2 {
		deep.WriteString(strings.Repeat(" ", i) + "k" + FormatNumber(float64(i)) + ":\n")
	}
	if _, err := Parse(deep.String()); err == nil || !strings.Contains(err.Error(), "深すぎ") {
		t.Errorf("block depth: %v", err)
	}
	for i := range 10 {
		ok.WriteString(strings.Repeat(" ", i) + "k" + FormatNumber(float64(i)) + ":\n")
	}
	if _, err := Parse(ok.String()); err != nil {
		t.Error(err)
	}
}

// 壊れた入力でパニックしないこと。記号の多い入力を大量に試す。
func TestNeverPanicsOnGarbage(t *testing.T) {
	alphabet := []rune("ab :-#|>[]{},'\"\\\n\t &*!~あ0.")
	r := rand.New(rand.NewPCG(7, 11))
	lengths := map[int]bool{}
	for range 20000 {
		n := r.IntN(40)
		lengths[n] = true
		s := make([]rune, n)
		for i := range s {
			s[i] = alphabet[r.IntN(len(alphabet))]
		}
		_, _ = Parse(string(s))
		Frontmatter(string(s))
	}
	if len(lengths) != 40 {
		t.Error("inputs should vary in length")
	}
}

func TestExtractsFrontmatter(t *testing.T) {
	fm, body, ok := Frontmatter("---\nname: x\n---\n# 本文\n")
	if !ok || fm != "name: x\n" || body != "# 本文\n" {
		t.Errorf("%q %q %v", fm, body, ok)
	}
	if _, _, ok := Frontmatter("# no frontmatter\n"); ok {
		t.Error("none")
	}
	if _, _, ok := Frontmatter("---\nname: x\n"); ok {
		t.Error("unclosed")
	}
	if fm, _, _ := Frontmatter("\ufeff---\r\nname: x\r\n---\r\n"); fm != "name: x\r\n" {
		t.Errorf("crlf: %q", fm)
	}
}
