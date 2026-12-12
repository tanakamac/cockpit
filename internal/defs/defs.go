// SPDX-License-Identifier: AGPL-3.0-only

// Package defs は .claude/ 配下の定義ファイルを読む。
//
//   - agents/**/*.md：サブエージェントの定義（名前・説明・モデル・ツール）
//
//   - skills/*/SKILL.md：スキル。frontmatter の cockpit.steps に手順を書けばプレイブックとして扱う
//
//     cockpit:
//     steps:
//
//   - id: implement
//     by: agent:implementer     # main / agent:<名前> / harness:<名前> / human
//     does: 小さな単位で実装する
//     next: [review]            # 次の手順の id。終わりは done
package defs

import (
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"

	"github.com/tanakamac/cockpit/internal/yaml"
)

const (
	// Done は手順の終わりを表す next の値。
	Done = "done"
	// maxFileBytes は1ファイルの大きさの上限。
	maxFileBytes = 256 * 1024
	// maxFiles は1つの根から読むファイル数の上限。
	maxFiles = 500
	// maxSteps は1つのプレイブックの手順数の上限。
	maxSteps = 200
	// maxDirDepth は agents/ の下を辿る深さ。
	maxDirDepth = 3
)

// RoleKind は手順の担い手の種類。
type RoleKind int

const (
	// Main はメインセッション（オーケストレーター）。
	Main RoleKind = iota
	Agent
	// Harness はテスト・Lint・hook などの検査。
	Harness
	// Human は人の判断。
	Human
	Other
)

// Role は手順を誰が担うか。Name は Agent・Harness・Other のときだけ使う。
type Role struct {
	Kind RoleKind
	Name string
}

// ParseRole は by の書き方を読む。名前だけなら、既知のエージェント名と一致すればエージェントとみなす。
func ParseRole(by string, agents map[string]bool) Role {
	by = strings.TrimSpace(by)
	if kind, name, ok := strings.Cut(by, ":"); ok {
		name = strings.TrimSpace(name)
		switch strings.TrimSpace(kind) {
		case "agent":
			return Role{Agent, name}
		case "harness":
			return Role{Harness, name}
		}
		return Role{Other, by}
	}
	switch {
	case by == "main":
		return Role{Kind: Main}
	case by == "human":
		return Role{Kind: Human}
	case agents[by]:
		return Role{Agent, by}
	}
	return Role{Other, by}
}

func (r Role) Label() string {
	switch r.Kind {
	case Main:
		return "メインセッション"
	case Agent:
		return "サブエージェント " + r.Name
	case Harness:
		return "ハーネス " + r.Name
	case Human:
		return "人の判断"
	}
	return r.Name
}

type AgentDef struct {
	Name, Description string
	// Model は空ならメインと同じ（inherit）。
	Model string
	Tools []string
	Path  string
}

type StepDef struct {
	ID    string
	By    Role
	Does  string
	Next  []string
	Model string
}

type SkillDef struct {
	Name, Description, Path string
	// Playbook は cockpit.steps があるか。あれば Steps に手順が入る。
	Playbook bool
	Steps    []StepDef
	// Warnings は読めたが問題のあった箇所（手順の参照切れなど）。
	Warnings []string
}

type Problem struct {
	Path, Message string
}

type Defs struct {
	Agents []AgentDef
	Skills []SkillDef
	// Problems は読めなかったファイル。
	Problems []Problem
}

// Agent は名前でエージェントを探す。
func (d *Defs) Agent(name string) *AgentDef {
	for i := range d.Agents {
		if d.Agents[i].Name == name {
			return &d.Agents[i]
		}
	}
	return nil
}

// AgentNames は既知のエージェント名の集合。
func (d *Defs) AgentNames() map[string]bool {
	names := map[string]bool{}
	for _, a := range d.Agents {
		names[a.Name] = true
	}
	return names
}

// DefaultRoots は既定で読む .claude フォルダ：作業フォルダのもの（優先）と、ホームのもの。
func DefaultRoots(cwd, home string) []string {
	roots := []string{filepath.Join(cwd, ".claude")}
	if home != "" {
		if user := filepath.Join(home, ".claude"); user != roots[0] {
			roots = append(roots, user)
		}
	}
	return roots
}

func get(v any, key string) any {
	if o, ok := v.(yaml.Object); ok {
		x, _ := o.Get(key)
		return x
	}
	return nil
}

func textOf(v any) string {
	switch v := v.(type) {
	case string:
		return strings.TrimSpace(v)
	case float64:
		return yaml.FormatNumber(v)
	case bool:
		return strconv.FormatBool(v)
	}
	return ""
}

// listOf は文字列のカンマ区切りでも、列でも受ける。
func listOf(v any) []string {
	var out []string
	switch v := v.(type) {
	case string:
		for _, s := range strings.Split(v, ",") {
			if s = strings.TrimSpace(s); s != "" {
				out = append(out, s)
			}
		}
	case []any:
		for _, i := range v {
			if s := textOf(i); s != "" {
				out = append(out, s)
			}
		}
	}
	return out
}

func readFrontmatter(text string) (any, error) {
	fm, _, ok := yaml.Frontmatter(text)
	if !ok {
		return yaml.Object{}, nil
	}
	v, err := yaml.Parse(fm)
	if err != nil {
		return nil, fmt.Errorf("frontmatter を読めません（%v）", err)
	}
	return v, nil
}

func ParseAgent(path, text string) (AgentDef, error) {
	fm, err := readFrontmatter(text)
	if err != nil {
		return AgentDef{}, err
	}
	name := textOf(get(fm, "name"))
	if name == "" {
		name = strings.TrimSuffix(filepath.Base(path), filepath.Ext(path))
	}
	if name == "" {
		return AgentDef{}, fmt.Errorf("名前がありません")
	}
	model := textOf(get(fm, "model"))
	if model == "inherit" {
		model = ""
	}
	return AgentDef{
		Name:        name,
		Description: textOf(get(fm, "description")),
		Model:       model,
		Tools:       listOf(get(fm, "tools")),
		Path:        path,
	}, nil
}

func ParseSkill(path, text string, agents map[string]bool) (SkillDef, error) {
	fm, err := readFrontmatter(text)
	if err != nil {
		return SkillDef{}, err
	}
	s := SkillDef{
		Name:        textOf(get(fm, "name")),
		Description: textOf(get(fm, "description")),
		Path:        path,
	}
	if s.Name == "" {
		s.Name = filepath.Base(filepath.Dir(path))
	}
	switch steps := get(get(fm, "cockpit"), "steps").(type) {
	case nil:
	case []any:
		s.Playbook = true
		s.Steps = parseSteps(steps, agents, &s.Warnings)
	default:
		s.Warnings = append(s.Warnings, "cockpit.steps は列（- id: ...）で書いてください")
	}
	return s, nil
}

func parseSteps(items []any, agents map[string]bool, warnings *[]string) []StepDef {
	warn := func(format string, args ...any) { *warnings = append(*warnings, fmt.Sprintf(format, args...)) }
	if len(items) > maxSteps {
		warn("手順が多すぎるため、先頭の %d 個だけを読みました", maxSteps)
		items = items[:maxSteps]
	}
	steps := []StepDef{}
	ids := map[string]bool{}
	for i, item := range items {
		id := textOf(get(item, "id"))
		switch {
		case id == "":
			warn("%d 番目の手順に id がありません", i+1)
			continue
		case id == Done:
			warn("`%s` は終わりを表すので手順の id には使えません", Done)
			continue
		case ids[id]:
			warn("手順 `%s` が重複しています", id)
			continue
		}
		ids[id] = true
		by := textOf(get(item, "by"))
		role := Role{Other, "担当未定"}
		if by == "" {
			warn("手順 `%s` に by（担当）がありません", id)
		} else {
			role = ParseRole(by, agents)
		}
		steps = append(steps, StepDef{
			ID:    id,
			By:    role,
			Does:  textOf(get(item, "does")),
			Next:  listOf(get(item, "next")),
			Model: textOf(get(item, "model")),
		})
	}
	for _, s := range steps {
		for _, n := range s.Next {
			if n != Done && !ids[n] {
				warn("手順 `%s` の次 `%s` が見つかりません", s.ID, n)
			}
		}
	}
	return steps
}

// Load は定義を読む。先に渡した根ほど優先され、同じ名前は後の根から読まない。
func Load(roots []string) Defs {
	var d Defs
	var agentFiles, skillFiles []string
	for _, root := range roots {
		var found []string
		walk(filepath.Join(root, "agents"), 0, &found)
		slices.Sort(found)
		agentFiles = append(agentFiles, found[:min(len(found), maxFiles)]...)
		var skills []string
		entries, _ := os.ReadDir(filepath.Join(root, "skills"))
		for _, e := range entries {
			p := filepath.Join(root, "skills", e.Name(), "SKILL.md")
			if info, err := os.Stat(p); err == nil && info.Mode().IsRegular() {
				skills = append(skills, p)
			}
		}
		slices.Sort(skills)
		skillFiles = append(skillFiles, skills[:min(len(skills), maxFiles)]...)
	}
	for _, path := range agentFiles {
		text, err := read(path)
		var a AgentDef
		if err == nil {
			a, err = ParseAgent(path, text)
		}
		switch {
		case err != nil:
			d.Problems = append(d.Problems, Problem{path, err.Error()})
		case d.Agent(a.Name) == nil:
			d.Agents = append(d.Agents, a)
		}
	}
	names := d.AgentNames()
	for _, path := range skillFiles {
		text, err := read(path)
		var s SkillDef
		if err == nil {
			s, err = ParseSkill(path, text, names)
		}
		switch {
		case err != nil:
			d.Problems = append(d.Problems, Problem{path, err.Error()})
		case !slices.ContainsFunc(d.Skills, func(x SkillDef) bool { return x.Name == s.Name }):
			d.Skills = append(d.Skills, s)
		}
	}
	return d
}

func read(path string) (string, error) {
	info, err := os.Stat(path)
	if err != nil {
		return "", err
	}
	if info.Size() > maxFileBytes {
		return "", fmt.Errorf("%d バイトを超えるため読みません", maxFileBytes)
	}
	b, err := os.ReadFile(path)
	return string(b), err
}

func walk(dir string, depth int, out *[]string) {
	if depth > maxDirDepth || len(*out) >= maxFiles {
		return
	}
	entries, err := os.ReadDir(dir)
	if err != nil {
		return
	}
	for _, e := range entries {
		p := filepath.Join(dir, e.Name())
		// シンボリックリンクのフォルダは辿らない（循環を避ける）。DirEntry の種類はリンクを辿らない。
		switch t := e.Type(); {
		case t.IsDir():
			walk(p, depth+1, out)
		case t.IsRegular() && filepath.Ext(p) == ".md":
			*out = append(*out, p)
		}
	}
}
