// SPDX-License-Identifier: AGPL-3.0-only

package defs

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
)

func set(names ...string) map[string]bool {
	m := map[string]bool{}
	for _, n := range names {
		m[n] = true
	}
	return m
}

func TestParsesRoles(t *testing.T) {
	known := set("reviewer")
	for by, want := range map[string]Role{
		"main":          {Kind: Main},
		"agent:impl":    {Agent, "impl"},
		"harness: test": {Harness, "test"},
		"human":         {Kind: Human},
		"reviewer":      {Agent, "reviewer"},
		"someone":       {Other, "someone"},
		"x:y":           {Other, "x:y"},
	} {
		if got := ParseRole(by, known); got != want {
			t.Errorf("%q: %+v want %+v", by, got, want)
		}
	}
}

func TestParsesAnAgent(t *testing.T) {
	a, err := ParseAgent("/x/agents/reviewer.md", "---\nname: reviewer\ndescription: 差分を読む\nmodel: claude-fable-5-2\ntools: Read, Grep\n---\n本文")
	if err != nil || a.Name != "reviewer" || a.Model != "claude-fable-5-2" || !slices.Equal(a.Tools, []string{"Read", "Grep"}) {
		t.Errorf("%+v %v", a, err)
	}
	// 名前がなければファイル名、model: inherit はモデル指定なしとして扱う
	a, err = ParseAgent("/x/agents/qa.md", "---\nmodel: inherit\ntools: [Bash]\n---\n")
	if err != nil || a.Name != "qa" || a.Model != "" || !slices.Equal(a.Tools, []string{"Bash"}) {
		t.Errorf("%+v %v", a, err)
	}
	if _, err := ParseAgent("/x/agents/bad.md", "---\nname: [\n---\n"); err == nil {
		t.Error("broken frontmatter accepted")
	}
}

func TestParsesAPlaybookAndReportsProblems(t *testing.T) {
	md := `---
name: ship
description: 実装からレビューまで
cockpit:
  steps:
    - id: implement
      by: agent:implementer
      does: 実装する
      next: [review]
    - id: review
      by: reviewer
      next: [implement, done, nowhere]
    - id: review
      by: main
    - by: main
---
`
	s, err := ParseSkill("/x/skills/ship/SKILL.md", md, set("reviewer"))
	if err != nil || !s.Playbook {
		t.Fatal(err)
	}
	var ids []string
	for _, st := range s.Steps {
		ids = append(ids, st.ID)
	}
	if !slices.Equal(ids, []string{"implement", "review"}) {
		t.Errorf("ids %v", ids)
	}
	if s.Steps[1].By != (Role{Agent, "reviewer"}) || !slices.Equal(s.Steps[1].Next, []string{"implement", "done", "nowhere"}) {
		t.Errorf("%+v", s.Steps[1])
	}
	w := strings.Join(s.Warnings, " / ")
	if !strings.Contains(w, "重複") || !strings.Contains(w, "id がありません") || !strings.Contains(w, "`nowhere` が見つかりません") {
		t.Error(w)
	}
}

func TestSkillsWithoutStepsOrFrontmatterStillLoad(t *testing.T) {
	s, err := ParseSkill("/x/skills/notes/SKILL.md", "# ただのスキル\n", nil)
	if err != nil || s.Name != "notes" || s.Playbook {
		t.Errorf("%+v %v", s, err)
	}
	s, _ = ParseSkill("/x/skills/bad/SKILL.md", "---\ncockpit:\n  steps: nope\n---\n", nil)
	if s.Playbook || len(s.Warnings) != 1 {
		t.Errorf("%+v", s)
	}
}

func TestLimitsTheNumberOfSteps(t *testing.T) {
	var b strings.Builder
	b.WriteString("---\ncockpit:\n  steps:\n")
	for i := range maxSteps + 5 {
		b.WriteString("    - {id: s" + strings.Repeat("x", i) + ", by: main}\n")
	}
	b.WriteString("---\n")
	s, err := ParseSkill("/x/skills/big/SKILL.md", b.String(), nil)
	if err != nil || len(s.Steps) != maxSteps || !strings.Contains(s.Warnings[0], "多すぎる") {
		t.Errorf("%d %v %v", len(s.Steps), s.Warnings, err)
	}
}

func TestLoadsFromRootsWithPriorityAndProblems(t *testing.T) {
	base := t.TempDir()
	proj := filepath.Join(base, "proj/.claude")
	user := filepath.Join(base, "home/.claude")
	for path, body := range map[string]string{
		proj + "/agents/reviewer.md":    "---\nname: reviewer\nmodel: opus\n---\n",
		proj + "/agents/team/qa.md":     "---\nname: qa\n---\n",
		user + "/agents/reviewer.md":    "---\nname: reviewer\nmodel: haiku\n---\n",
		user + "/agents/broken.md":      "---\nname: [oops\n---\n",
		user + "/agents/huge.md":        strings.Repeat("x", maxFileBytes+1),
		proj + "/skills/ship/SKILL.md":  "---\ncockpit:\n  steps:\n    - id: r\n      by: reviewer\n      next: [done]\n---\n",
		user + "/skills/ship/SKILL.md":  "---\nname: ship\n---\n",
		user + "/skills/other/SKILL.md": "plain\n",
	} {
		os.MkdirAll(filepath.Dir(path), 0o755)
		os.WriteFile(path, []byte(body), 0o644)
	}
	// フォルダへのシンボリックリンクは辿らない（循環しない）。
	os.Symlink(proj+"/agents", proj+"/agents/team/loop")
	d := Load([]string{proj, user})
	if a := d.Agent("reviewer"); a == nil || a.Model != "opus" {
		t.Errorf("priority: %+v", a)
	}
	if d.Agent("qa") == nil {
		t.Error("agents in subfolders are found")
	}
	if len(d.Problems) != 2 {
		t.Errorf("problems: %+v", d.Problems)
	}
	if len(d.Skills) != 2 || d.Skills[0].Name != "ship" || d.Skills[1].Name != "other" {
		t.Fatalf("skills: %+v", d.Skills)
	}
	if d.Skills[0].Steps[0].By != (Role{Agent, "reviewer"}) {
		t.Errorf("%+v", d.Skills[0].Steps[0])
	}
}

func TestMissingRootsAreFine(t *testing.T) {
	d := Load([]string{"/definitely/not/here/.claude"})
	if len(d.Agents)+len(d.Skills)+len(d.Problems) != 0 {
		t.Errorf("%+v", d)
	}
}

func TestDefaultRoots(t *testing.T) {
	if r := DefaultRoots("/w", "/h"); !slices.Equal(r, []string{"/w/.claude", "/h/.claude"}) {
		t.Error(r)
	}
	if r := DefaultRoots("/h", "/h"); len(r) != 1 {
		t.Error(r)
	}
}
