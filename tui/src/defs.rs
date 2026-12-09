// SPDX-License-Identifier: AGPL-3.0-only

//! `.claude/` 配下の定義ファイルを読む。
//!
//! - `agents/**/*.md`：サブエージェントの定義（名前・説明・モデル・ツール）
//! - `skills/*/SKILL.md`：スキル。frontmatter の `cockpit.steps` に手順を書けばプレイブックとして扱う
//!
//! ```yaml
//! cockpit:
//!   steps:
//!     - id: implement
//!       by: agent:implementer     # main / agent:<名前> / harness:<名前> / human
//!       does: 小さな単位で実装する
//!       next: [review]            # 次の手順の id。終わりは done
//! ```

use crate::json::Value;
use crate::yaml;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// 手順の終わりを表す `next` の値。
pub const DONE: &str = "done";
/// 1ファイルの大きさの上限。
const MAX_FILE_BYTES: u64 = 256 * 1024;
/// 1つの根から読むファイル数の上限。
const MAX_FILES: usize = 500;
/// 1つのプレイブックの手順数の上限。
const MAX_STEPS: usize = 200;
/// `agents/` の下を辿る深さ。
const MAX_DIR_DEPTH: usize = 3;

/// 手順を誰が担うか。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Role {
    /// メインセッション（オーケストレーター）
    Main,
    Agent(String),
    /// テスト・Lint・hook などの検査
    Harness(String),
    /// 人の判断
    Human,
    Other(String),
}

impl Role {
    /// `by` の書き方を読む。名前だけなら、既知のエージェント名と一致すればエージェントとみなす。
    pub fn parse(by: &str, agents: &HashSet<String>) -> Role {
        let by = by.trim();
        if let Some((kind, name)) = by.split_once(':') {
            let name = name.trim().to_owned();
            return match kind.trim() {
                "agent" => Role::Agent(name),
                "harness" => Role::Harness(name),
                _ => Role::Other(by.to_owned()),
            };
        }
        match by {
            "main" => Role::Main,
            "human" => Role::Human,
            _ if agents.contains(by) => Role::Agent(by.to_owned()),
            _ => Role::Other(by.to_owned()),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Role::Main => "メインセッション".into(),
            Role::Agent(n) => format!("サブエージェント {n}"),
            Role::Harness(n) => format!("ハーネス {n}"),
            Role::Human => "人の判断".into(),
            Role::Other(n) => n.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgentDef {
    pub name: String,
    pub description: String,
    pub model: Option<String>,
    pub tools: Vec<String>,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StepDef {
    pub id: String,
    pub by: Role,
    pub does: String,
    pub next: Vec<String>,
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SkillDef {
    pub name: String,
    pub description: String,
    pub path: PathBuf,
    /// `cockpit.steps` があればプレイブック。
    pub steps: Option<Vec<StepDef>>,
    /// 読めたが問題のあった箇所（手順の参照切れなど）。
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub path: PathBuf,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Defs {
    pub agents: Vec<AgentDef>,
    pub skills: Vec<SkillDef>,
    /// 読めなかったファイル。
    pub problems: Vec<Problem>,
}

impl Defs {
    pub fn agent(&self, name: &str) -> Option<&AgentDef> {
        self.agents.iter().find(|a| a.name == name)
    }
}

/// 既定で読む `.claude` フォルダ：作業フォルダのもの（優先）と、ホームのもの。
pub fn default_roots(cwd: &Path, home: Option<&Path>) -> Vec<PathBuf> {
    let mut roots = vec![cwd.join(".claude")];
    if let Some(h) = home {
        let user = h.join(".claude");
        if !roots.contains(&user) {
            roots.push(user);
        }
    }
    roots
}

fn text_of(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.trim().to_owned(),
        Some(Value::Number(_) | Value::Bool(_)) => crate::json::to_string(v.expect("some")),
        _ => String::new(),
    }
}

/// 文字列のカンマ区切りでも、列でも受ける。
fn list_of(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::String(s)) => s
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|i| text_of(Some(i)))
            .filter(|s| !s.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

fn read_frontmatter(text: &str) -> Result<Value, String> {
    match yaml::frontmatter(text) {
        None => Ok(Value::Object(Vec::new())),
        Some((fm, _)) => yaml::parse(fm).map_err(|e| format!("frontmatter を読めません（{e}）")),
    }
}

pub fn parse_agent(path: &Path, text: &str) -> Result<AgentDef, String> {
    let fm = read_frontmatter(text)?;
    let name = text_of(fm.get("name"));
    let name = if name.is_empty() {
        path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_owned()
    } else {
        name
    };
    if name.is_empty() {
        return Err("名前がありません".into());
    }
    Ok(AgentDef {
        name,
        description: text_of(fm.get("description")),
        model: Some(text_of(fm.get("model"))).filter(|m| !m.is_empty() && m != "inherit"),
        tools: list_of(fm.get("tools")),
        path: path.to_owned(),
    })
}

pub fn parse_skill(path: &Path, text: &str, agents: &HashSet<String>) -> Result<SkillDef, String> {
    let fm = read_frontmatter(text)?;
    let dir_name = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_owned();
    let name = Some(text_of(fm.get("name")))
        .filter(|n| !n.is_empty())
        .unwrap_or(dir_name);
    let mut warnings = Vec::new();
    let steps = match fm.get("cockpit").and_then(|c| c.get("steps")) {
        None => None,
        Some(Value::Array(items)) => Some(parse_steps(items, agents, &mut warnings)),
        Some(_) => {
            warnings.push("cockpit.steps は列（- id: ...）で書いてください".into());
            None
        }
    };
    Ok(SkillDef {
        name,
        description: text_of(fm.get("description")),
        path: path.to_owned(),
        steps,
        warnings,
    })
}

fn parse_steps(items: &[Value], agents: &HashSet<String>, warnings: &mut Vec<String>) -> Vec<StepDef> {
    if items.len() > MAX_STEPS {
        warnings.push(format!("手順が多すぎるため、先頭の {MAX_STEPS} 個だけを読みました"));
    }
    let mut steps: Vec<StepDef> = Vec::new();
    for (i, item) in items.iter().take(MAX_STEPS).enumerate() {
        let id = text_of(item.get("id"));
        if id.is_empty() {
            warnings.push(format!("{} 番目の手順に id がありません", i + 1));
            continue;
        }
        if id == DONE {
            warnings.push(format!("`{DONE}` は終わりを表すので手順の id には使えません"));
            continue;
        }
        if steps.iter().any(|s| s.id == id) {
            warnings.push(format!("手順 `{id}` が重複しています"));
            continue;
        }
        let by = text_of(item.get("by"));
        if by.is_empty() {
            warnings.push(format!("手順 `{id}` に by（担当）がありません"));
        }
        steps.push(StepDef {
            by: if by.is_empty() {
                Role::Other("担当未定".into())
            } else {
                Role::parse(&by, agents)
            },
            does: text_of(item.get("does")),
            next: list_of(item.get("next")),
            model: Some(text_of(item.get("model"))).filter(|m| !m.is_empty()),
            id,
        });
    }
    let ids: HashSet<&str> = steps.iter().map(|s| s.id.as_str()).collect();
    for s in &steps {
        for n in &s.next {
            if n != DONE && !ids.contains(n.as_str()) {
                warnings.push(format!("手順 `{}` の次 `{n}` が見つかりません", s.id));
            }
        }
    }
    steps
}

/// 定義を読む。先に渡した根ほど優先され、同じ名前は後の根から読まない。
pub fn load(roots: &[PathBuf]) -> Defs {
    let mut defs = Defs::default();
    let mut agent_files = Vec::new();
    let mut skill_files = Vec::new();
    for root in roots {
        let mut found = Vec::new();
        walk(&root.join("agents"), 0, &mut found);
        found.sort();
        agent_files.extend(found.into_iter().take(MAX_FILES));
        let mut skills = Vec::new();
        if let Ok(entries) = std::fs::read_dir(root.join("skills")) {
            for e in entries.flatten() {
                let p = e.path().join("SKILL.md");
                if p.is_file() {
                    skills.push(p);
                }
            }
        }
        skills.sort();
        skill_files.extend(skills.into_iter().take(MAX_FILES));
    }

    for path in agent_files {
        match read(&path).and_then(|t| parse_agent(&path, &t)) {
            Ok(a) if defs.agents.iter().any(|x| x.name == a.name) => {}
            Ok(a) => defs.agents.push(a),
            Err(message) => defs.problems.push(Problem { path, message }),
        }
    }
    let names: HashSet<String> = defs.agents.iter().map(|a| a.name.clone()).collect();
    for path in skill_files {
        match read(&path).and_then(|t| parse_skill(&path, &t, &names)) {
            Ok(s) if defs.skills.iter().any(|x| x.name == s.name) => {}
            Ok(s) => defs.skills.push(s),
            Err(message) => defs.problems.push(Problem { path, message }),
        }
    }
    defs
}

fn read(path: &Path) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() > MAX_FILE_BYTES {
        return Err(format!("{MAX_FILE_BYTES} バイトを超えるため読みません"));
    }
    std::fs::read_to_string(path).map_err(|e| e.to_string())
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_DIR_DEPTH || out.len() >= MAX_FILES {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let p = e.path();
        // シンボリックリンクのフォルダは辿らない（循環を避ける）。
        if ft.is_dir() {
            walk(&p, depth + 1, out);
        } else if ft.is_file() && p.extension().is_some_and(|x| x == "md") {
            out.push(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agents(names: &[&str]) -> HashSet<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_roles() {
        let known = agents(&["reviewer"]);
        assert_eq!(Role::parse("main", &known), Role::Main);
        assert_eq!(Role::parse("agent:impl", &known), Role::Agent("impl".into()));
        assert_eq!(Role::parse("harness: test", &known), Role::Harness("test".into()));
        assert_eq!(Role::parse("human", &known), Role::Human);
        assert_eq!(Role::parse("reviewer", &known), Role::Agent("reviewer".into()));
        assert_eq!(Role::parse("someone", &known), Role::Other("someone".into()));
    }

    #[test]
    fn parses_an_agent() {
        let md = "---\nname: reviewer\ndescription: 差分を読む\nmodel: claude-fable-5-2\ntools: Read, Grep\n---\n本文";
        let a = parse_agent(Path::new("/x/agents/reviewer.md"), md).unwrap();
        assert_eq!(
            (a.name.as_str(), a.model.as_deref()),
            ("reviewer", Some("claude-fable-5-2"))
        );
        assert_eq!(a.tools, ["Read", "Grep"]);
        // 名前がなければファイル名、model: inherit はモデル指定なしとして扱う
        let a = parse_agent(
            Path::new("/x/agents/qa.md"),
            "---\nmodel: inherit\ntools: [Bash]\n---\n",
        )
        .unwrap();
        assert_eq!(
            (a.name.as_str(), a.model, a.tools),
            ("qa", None, vec!["Bash".to_string()])
        );
        assert!(parse_agent(Path::new("/x/agents/bad.md"), "---\nname: [\n---\n").is_err());
    }

    #[test]
    fn parses_a_playbook_and_reports_problems() {
        let md = "\
---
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
";
        let s = parse_skill(Path::new("/x/skills/ship/SKILL.md"), md, &agents(&["reviewer"])).unwrap();
        let steps = s.steps.unwrap();
        assert_eq!(
            steps.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["implement", "review"]
        );
        assert_eq!(steps[1].by, Role::Agent("reviewer".into()));
        assert_eq!(steps[1].next, ["implement", "done", "nowhere"]);
        let w = s.warnings.join(" / ");
        assert!(
            w.contains("重複") && w.contains("id がありません") && w.contains("`nowhere` が見つかりません"),
            "{w}"
        );
    }

    #[test]
    fn skills_without_steps_or_frontmatter_still_load() {
        let s = parse_skill(Path::new("/x/skills/notes/SKILL.md"), "# ただのスキル\n", &agents(&[])).unwrap();
        assert_eq!((s.name.as_str(), s.steps.is_none()), ("notes", true));
    }

    #[test]
    fn loads_from_roots_with_priority_and_problems() {
        let base = std::env::temp_dir().join(format!("cockpit-defs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let proj = base.join("proj/.claude");
        let user = base.join("home/.claude");
        for (path, body) in [
            (
                proj.join("agents/reviewer.md"),
                "---\nname: reviewer\nmodel: opus\n---\n",
            ),
            (proj.join("agents/team/qa.md"), "---\nname: qa\n---\n"),
            (
                user.join("agents/reviewer.md"),
                "---\nname: reviewer\nmodel: haiku\n---\n",
            ),
            (user.join("agents/broken.md"), "---\nname: [oops\n---\n"),
            (
                proj.join("skills/ship/SKILL.md"),
                "---\ncockpit:\n  steps:\n    - id: r\n      by: reviewer\n      next: [done]\n---\n",
            ),
            (user.join("skills/ship/SKILL.md"), "---\nname: ship\n---\n"),
            (user.join("skills/other/SKILL.md"), "plain\n"),
        ] {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        }
        let defs = load(&[proj.clone(), user.clone()]);
        assert_eq!(defs.agent("reviewer").and_then(|a| a.model.as_deref()), Some("opus"));
        assert!(defs.agent("qa").is_some(), "agents in subfolders are found");
        assert_eq!(defs.problems.len(), 1);
        assert_eq!(
            defs.skills.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["ship", "other"]
        );
        let ship = &defs.skills[0];
        assert_eq!(ship.steps.as_ref().unwrap()[0].by, Role::Agent("reviewer".into()));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn missing_roots_are_fine() {
        let d = load(&[PathBuf::from("/definitely/not/here/.claude")]);
        assert_eq!(d, Defs::default());
    }
}
