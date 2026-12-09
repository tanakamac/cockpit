// SPDX-License-Identifier: AGPL-3.0-only

//! frontmatter に使う範囲だけの YAML を読み、`json::Value` にする。
//!
//! 外のライブラリに替えたくなったら、このファイルの `parse` と `frontmatter` の中身だけを
//! 差し替えればよい（呼び出し側は `json::Value` しか見ない）。
//!
//! 読めるもの：ブロックのマッピングと列、列の中のマッピング、`[a, b]` と `{k: v}` のフロー表記、
//! 引用符つき文字列、`|` と `>` のブロックスカラー、真偽値・null・数値、`#` コメント。
//! 読めないもの：アンカーとエイリアス、タグ、複数ドキュメント、複数行のフロー表記。

use crate::json::Value;
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub struct YamlError {
    /// 1始まりの行番号（frontmatter の中での位置）。
    pub line: usize,
    pub message: String,
}

impl fmt::Display for YamlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} 行目: {}", self.line, self.message)
    }
}

impl std::error::Error for YamlError {}

/// Markdown の先頭の `---` で囲まれた部分を取り出す。frontmatter がなければ None。
/// 返り値は（frontmatter の本文, それ以降の本文）。
pub fn frontmatter(markdown: &str) -> Option<(&str, &str)> {
    let text = markdown.strip_prefix('\u{feff}').unwrap_or(markdown);
    let rest = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n"))?;
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed == "---" || trimmed == "..." {
            return Some((&rest[..offset], &rest[offset + line.len()..]));
        }
        offset += line.len();
    }
    None
}

#[derive(Debug, Clone)]
struct Line<'a> {
    no: usize,
    indent: usize,
    /// インデントを除いた内容（末尾の空白は除く）。
    text: &'a str,
    /// 行全体（末尾の空白は除く）。ブロックスカラーで深いインデントを残すのに使う。
    raw: &'a str,
}

/// 受け付ける大きさの上限。frontmatter には十分で、悪意のある巨大な入力は読まない。
pub const MAX_BYTES: usize = 256 * 1024;
/// 入れ子の深さの上限（ブロックとフロー表記の合計）。
pub const MAX_DEPTH: usize = 64;

pub fn parse(src: &str) -> Result<Value, YamlError> {
    if src.len() > MAX_BYTES {
        return Err(err(1, format!("{MAX_BYTES} バイトを超えています")));
    }
    let lines: Vec<Line> = src
        .lines()
        .enumerate()
        .map(|(i, raw)| {
            let raw = raw.trim_end();
            let indent = raw.len() - raw.trim_start_matches(' ').len();
            Line {
                no: i + 1,
                indent,
                text: &raw[indent..],
                raw,
            }
        })
        .collect();
    if lines.iter().any(|l| l.text.starts_with('\t')) {
        let l = lines.iter().find(|l| l.text.starts_with('\t')).expect("found");
        return Err(err(l.no, "インデントにタブは使えません"));
    }
    let mut p = Parser { lines, depth: 0 };
    let Some(first) = p.next_content(0) else {
        return Ok(Value::Object(Vec::new()));
    };
    let indent = p.lines[first].indent;
    let (v, next) = p.block(first, indent)?;
    if let Some(i) = p.next_content(next) {
        return Err(err(p.lines[i].no, "インデントが合いません"));
    }
    Ok(v)
}

fn err(line: usize, message: impl Into<String>) -> YamlError {
    YamlError {
        line,
        message: message.into(),
    }
}

struct Parser<'a> {
    lines: Vec<Line<'a>>,
    depth: usize,
}

fn is_blank_or_comment(text: &str) -> bool {
    text.is_empty() || text.starts_with('#')
}

/// 引用符の外にある ` #` 以降をコメントとして落とす。
fn strip_comment(s: &str) -> &str {
    let (mut in_single, mut in_double) = (false, false);
    let bytes = s.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'\'' if !in_double => in_single = !in_single,
            b'"' if !in_single && (i == 0 || bytes[i - 1] != b'\\') => in_double = !in_double,
            b'#' if !in_single && !in_double && (i == 0 || bytes[i - 1] == b' ') => return s[..i].trim_end(),
            _ => {}
        }
    }
    s
}

/// `key: value` の区切り位置。引用符やフロー表記の中の `:` は見ない。
fn split_key(s: &str) -> Option<(&str, &str)> {
    let (mut in_single, mut in_double, mut depth) = (false, false, 0i32);
    let bytes = s.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'\'' if !in_double => in_single = !in_single,
            b'"' if !in_single => in_double = !in_double,
            b'[' | b'{' if !in_single && !in_double => depth += 1,
            b']' | b'}' if !in_single && !in_double => depth -= 1,
            b':' if !in_single && !in_double && depth == 0 && (i + 1 == bytes.len() || bytes[i + 1] == b' ') => {
                return Some((s[..i].trim(), s[i + 1..].trim()));
            }
            _ => {}
        }
    }
    None
}

fn is_seq_item(text: &str) -> bool {
    text == "-" || text.starts_with("- ")
}

impl<'a> Parser<'a> {
    fn next_content(&self, from: usize) -> Option<usize> {
        (from..self.lines.len()).find(|&i| !is_blank_or_comment(self.lines[i].text))
    }

    /// `start` 行から、インデント `indent` のブロック（マッピングか列）を読む。
    fn block(&mut self, start: usize, indent: usize) -> Result<(Value, usize), YamlError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(err(self.lines[start].no, "入れ子が深すぎます"));
        }
        let r = if is_seq_item(self.lines[start].text) {
            self.sequence(start, indent)
        } else {
            self.mapping(start, indent)
        };
        self.depth -= 1;
        r
    }

    fn sequence(&mut self, start: usize, indent: usize) -> Result<(Value, usize), YamlError> {
        let mut items = Vec::new();
        let mut i = start;
        while let Some(j) = self.next_content(i) {
            let line = self.lines[j].clone();
            if line.indent < indent {
                return Ok((Value::Array(items), j));
            }
            if line.indent > indent || !is_seq_item(line.text) {
                if line.indent == indent {
                    return Ok((Value::Array(items), j));
                }
                return Err(err(line.no, "列の要素のインデントが合いません"));
            }
            let content = strip_comment(line.text[1..].trim_start());
            let inner_indent = indent + (line.text.len() - line.text[1..].trim_start().len());
            if content.is_empty() {
                // `-` だけの行：中身は次の行から。
                match self.next_content(j + 1) {
                    Some(k) if self.lines[k].indent > indent => {
                        let (v, next) = self.block(k, self.lines[k].indent)?;
                        items.push(v);
                        i = next;
                    }
                    _ => {
                        items.push(Value::Null);
                        i = j + 1;
                    }
                }
            } else if is_seq_item(content)
                || (split_key(content).is_some() && !content.starts_with(['[', '{', '"', '\'']))
            {
                // `- key: value` は、その位置から始まるマッピングとして読む（`- - a` は列の列）。
                self.lines[j] = Line {
                    no: line.no,
                    indent: inner_indent,
                    text: &line.text[line.text.len() - line.text[1..].trim_start().len()..],
                    raw: line.raw,
                };
                let (v, next) = self.block(j, inner_indent)?;
                items.push(v);
                i = next;
            } else {
                let (v, next) = self.value(content, j, indent)?;
                items.push(v);
                i = next;
            }
        }
        Ok((Value::Array(items), self.lines.len()))
    }

    fn mapping(&mut self, start: usize, indent: usize) -> Result<(Value, usize), YamlError> {
        let mut entries: Vec<(String, Value)> = Vec::new();
        let mut i = start;
        while let Some(j) = self.next_content(i) {
            let line = self.lines[j].clone();
            if line.indent < indent {
                return Ok((Value::Object(entries), j));
            }
            if line.indent > indent {
                return Err(err(line.no, "インデントが深すぎます"));
            }
            if is_seq_item(line.text) {
                return Ok((Value::Object(entries), j));
            }
            let text = strip_comment(line.text);
            let (key, rest) = split_key(text).ok_or_else(|| err(line.no, "`キー: 値` の形ではありません"))?;
            let key = scalar_string(key, line.no)?;
            if entries.iter().any(|(k, _)| *k == key) {
                return Err(err(line.no, format!("キー `{key}` が重複しています")));
            }
            let (v, next) = if rest.is_empty() {
                match self.next_content(j + 1) {
                    // 値が次の行から：深いインデント、または同じ深さの列（`key:\n- a` の書き方）。
                    Some(k)
                        if self.lines[k].indent > indent
                            || (self.lines[k].indent == indent && is_seq_item(self.lines[k].text)) =>
                    {
                        self.block(k, self.lines[k].indent)?
                    }
                    _ => (Value::Null, j + 1),
                }
            } else {
                self.value(rest, j, indent)?
            };
            entries.push((key, v));
            i = next;
        }
        Ok((Value::Object(entries), self.lines.len()))
    }

    /// 1行に書かれた値。ブロックスカラーなら後続の行も読む。
    fn value(&mut self, text: &str, at: usize, indent: usize) -> Result<(Value, usize), YamlError> {
        let no = self.lines[at].no;
        if let Some(style) = text.strip_prefix(['|', '>']).map(|rest| (text.as_bytes()[0], rest)) {
            let (kind, chomp) = style;
            if chomp.chars().all(|c| matches!(c, '-' | '+')) {
                return Ok(self.block_scalar(at, indent, kind == b'>', chomp));
            }
        }
        if text.starts_with(['&', '*', '!']) {
            return Err(err(no, "アンカー・エイリアス・タグには対応していません"));
        }
        if text.starts_with(['[', '{']) {
            let mut f = Flow {
                s: text.as_bytes(),
                pos: 0,
                line: no,
                depth: self.depth,
            };
            let v = f.value()?;
            f.ws();
            if f.pos != f.s.len() {
                return Err(err(no, "フロー表記の後ろに余分な文字があります"));
            }
            return Ok((v, at + 1));
        }
        Ok((scalar(text, no)?, at + 1))
    }

    fn block_scalar(&self, at: usize, indent: usize, folded: bool, chomp: &str) -> (Value, usize) {
        let mut body: Vec<&str> = Vec::new();
        let mut block_indent = None;
        let mut i = at + 1;
        while i < self.lines.len() {
            let l = &self.lines[i];
            if l.text.is_empty() {
                body.push("");
                i += 1;
                continue;
            }
            let bi = *block_indent.get_or_insert(l.indent);
            if l.indent < bi || l.indent <= indent {
                break;
            }
            // 余分なインデントは内容の一部として残す。
            body.push(self.raw_from(l, bi));
            i += 1;
        }
        // 末尾の空行はブロックの外。
        let trailing = body.iter().rev().take_while(|l| l.is_empty()).count();
        let end_lines = body.len() - trailing;
        let mut text = String::new();
        for (k, line) in body[..end_lines].iter().enumerate() {
            if k > 0 {
                let prev = body[k - 1];
                if !folded {
                    text.push('\n');
                } else if line.is_empty() {
                    // 折り返しでは、空行1つが改行1つになる。
                    text.push('\n');
                } else if !prev.is_empty() {
                    let keep = line.starts_with(' ') || prev.starts_with(' ');
                    text.push(if keep { '\n' } else { ' ' });
                }
            }
            text.push_str(line);
        }
        match chomp {
            "-" => {}
            "+" => text.push_str(&"\n".repeat(trailing + 1)),
            _ => {
                if !text.is_empty() {
                    text.push('\n');
                }
            }
        }
        (Value::String(text), i - trailing.min(i - at - 1))
    }

    fn raw_from(&self, l: &Line<'a>, from_indent: usize) -> &'a str {
        // ブロックの基準より深いインデントは、内容の一部として残す。
        &l.raw[from_indent.min(l.raw.len())..]
    }
}

fn scalar_string(s: &str, line: usize) -> Result<String, YamlError> {
    match scalar(s, line)? {
        Value::String(s) => Ok(s),
        Value::Null => Ok("null".into()),
        Value::Bool(b) => Ok(b.to_string()),
        Value::Number(n) => Ok(crate::json::to_string(&Value::Number(n))),
        _ => Err(err(line, "キーに使えない値です")),
    }
}

fn scalar(s: &str, line: usize) -> Result<Value, YamlError> {
    let s = s.trim();
    if let Some(inner) = s.strip_prefix('"') {
        let inner = inner
            .strip_suffix('"')
            .ok_or_else(|| err(line, "`\"` が閉じていません"))?;
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('/') => out.push('/'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => return Err(err(line, "`\\` で終わっています")),
            }
        }
        return Ok(Value::String(out));
    }
    if let Some(inner) = s.strip_prefix('\'') {
        let inner = inner
            .strip_suffix('\'')
            .ok_or_else(|| err(line, "`'` が閉じていません"))?;
        return Ok(Value::String(inner.replace("''", "'")));
    }
    Ok(match s {
        "" | "~" | "null" | "Null" | "NULL" => Value::Null,
        "true" | "True" | "TRUE" => Value::Bool(true),
        "false" | "False" | "FALSE" => Value::Bool(false),
        _ => {
            let numeric = s
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.' | b'e' | b'E'))
                && s.bytes().any(|b| b.is_ascii_digit());
            match s.parse::<f64>() {
                Ok(n) if numeric && n.is_finite() => Value::Number(n),
                _ => Value::String(s.to_owned()),
            }
        }
    })
}

/// `[a, b]` と `{k: v}` を1行の中で読む。
struct Flow<'a> {
    s: &'a [u8],
    pos: usize,
    line: usize,
    depth: usize,
}

impl Flow<'_> {
    fn ws(&mut self) {
        while self.s.get(self.pos) == Some(&b' ') {
            self.pos += 1;
        }
    }

    fn value(&mut self) -> Result<Value, YamlError> {
        self.ws();
        if matches!(self.s.get(self.pos), Some(b'[' | b'{')) {
            self.depth += 1;
            if self.depth > MAX_DEPTH {
                return Err(err(self.line, "入れ子が深すぎます"));
            }
            let r = self.collection();
            self.depth -= 1;
            return r;
        }
        self.atom(false)
    }

    fn collection(&mut self) -> Result<Value, YamlError> {
        match self.s.get(self.pos) {
            Some(b'[') => {
                self.pos += 1;
                let mut items = Vec::new();
                loop {
                    self.ws();
                    if self.s.get(self.pos) == Some(&b']') {
                        self.pos += 1;
                        return Ok(Value::Array(items));
                    }
                    items.push(self.value()?);
                    self.ws();
                    match self.s.get(self.pos) {
                        Some(b',') => self.pos += 1,
                        Some(b']') => {}
                        _ => return Err(err(self.line, "`[` が閉じていません")),
                    }
                }
            }
            Some(b'{') => {
                self.pos += 1;
                let mut entries: Vec<(String, Value)> = Vec::new();
                loop {
                    self.ws();
                    if self.s.get(self.pos) == Some(&b'}') {
                        self.pos += 1;
                        return Ok(Value::Object(entries));
                    }
                    let key = match self.atom(true)? {
                        Value::String(k) => k,
                        other => crate::json::to_string(&other),
                    };
                    self.ws();
                    if self.s.get(self.pos) != Some(&b':') {
                        return Err(err(self.line, "フロー表記のマッピングに `:` がありません"));
                    }
                    self.pos += 1;
                    let v = self.value()?;
                    entries.push((key, v));
                    self.ws();
                    match self.s.get(self.pos) {
                        Some(b',') => self.pos += 1,
                        Some(b'}') => {}
                        _ => return Err(err(self.line, "`{` が閉じていません")),
                    }
                }
            }
            _ => self.atom(false),
        }
    }

    /// 引用符つき、またはプレーンな値。`key` なら `:` でも止まる。
    fn atom(&mut self, key: bool) -> Result<Value, YamlError> {
        self.ws();
        let start = self.pos;
        match self.s.get(self.pos) {
            Some(q @ (b'"' | b'\'')) => {
                let q = *q;
                self.pos += 1;
                while let Some(&c) = self.s.get(self.pos) {
                    self.pos += 1;
                    if c == b'\\' && q == b'"' {
                        self.pos += 1;
                    } else if c == q {
                        if q == b'\'' && self.s.get(self.pos) == Some(&b'\'') {
                            self.pos += 1;
                            continue;
                        }
                        let text = std::str::from_utf8(&self.s[start..self.pos])
                            .map_err(|_| err(self.line, "UTF-8 ではありません"))?;
                        return scalar(text, self.line);
                    }
                }
                Err(err(self.line, "引用符が閉じていません"))
            }
            _ => {
                while let Some(&c) = self.s.get(self.pos) {
                    if matches!(c, b',' | b']' | b'}')
                        || (key && c == b':')
                        || (c == b':' && self.s.get(self.pos + 1) == Some(&b' '))
                    {
                        break;
                    }
                    self.pos += 1;
                }
                let text = std::str::from_utf8(&self.s[start..self.pos])
                    .map_err(|_| err(self.line, "UTF-8 ではありません"))?;
                scalar(text, self.line)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    fn y(src: &str) -> String {
        json::to_string(&parse(src).unwrap())
    }

    #[test]
    fn reads_a_typical_agent_frontmatter() {
        let src = "name: reviewer\ndescription: 差分を読んで指摘する # コメント\nmodel: claude-fable-5-2\ntools: Read, Grep\n";
        assert_eq!(
            y(src),
            r#"{"name":"reviewer","description":"差分を読んで指摘する","model":"claude-fable-5-2","tools":"Read, Grep"}"#
        );
    }

    #[test]
    fn reads_nested_mappings_and_sequences_of_mappings() {
        let src = "\
cockpit:
  steps:
    - id: plan
      by: main
      next: [implement]
    - id: implement
      by: agent:implementer
      does: \"実装する: 小さく\"
      next:
        - review
        - done
";
        assert_eq!(
            y(src),
            r#"{"cockpit":{"steps":[{"id":"plan","by":"main","next":["implement"]},{"id":"implement","by":"agent:implementer","does":"実装する: 小さく","next":["review","done"]}]}}"#
        );
    }

    #[test]
    fn reads_sequences_at_the_same_indent_as_their_key() {
        assert_eq!(
            y("tools:\n- Read\n- Grep\nmodel: x\n"),
            r#"{"tools":["Read","Grep"],"model":"x"}"#
        );
    }

    #[test]
    fn reads_flow_mappings_and_scalars() {
        assert_eq!(
            y("a: {x: 1, y: [true, null, 'it''s'], z: \"q, r\"}\nb: -2.5\nc: ~\nd: 'x: y'\n"),
            r#"{"a":{"x":1,"y":[true,null,"it's"],"z":"q, r"},"b":-2.5,"c":null,"d":"x: y"}"#
        );
    }

    #[test]
    fn reads_block_scalars() {
        let src = "lit: |\n  one\n  two\n\nfold: >-\n  a\n  b\n\n  c\nafter: 1\n";
        let v = parse(src).unwrap();
        assert_eq!(v.str_at("lit"), Some("one\ntwo\n"));
        assert_eq!(v.str_at("fold"), Some("a b\nc"));
        assert_eq!(v.get("after").and_then(Value::as_f64), Some(1.0));
    }

    #[test]
    fn empty_values_and_documents() {
        assert_eq!(y("a:\nb: 2\n"), r#"{"a":null,"b":2}"#);
        assert_eq!(y(""), "{}");
        assert_eq!(y("# only a comment\n"), "{}");
    }

    #[test]
    fn reports_errors_with_line_numbers() {
        assert_eq!(parse("a: 1\n  b: 2\n").unwrap_err().line, 2);
        assert_eq!(parse("a: 1\na: 2\n").unwrap_err().line, 2);
        assert!(parse("a: &x 1\n").is_err());
        assert!(parse("a: [1, 2\n").is_err());
        assert!(parse("just text\n").is_err());
        assert!(parse("a:\n\tb: 1\n").is_err());
    }

    #[test]
    fn enforces_size_and_depth_limits() {
        assert!(parse(&"a".repeat(MAX_BYTES + 1)).is_err());
        let deep_flow = format!("a: {}{}", "[".repeat(MAX_DEPTH + 1), "]".repeat(MAX_DEPTH + 1));
        assert!(parse(&deep_flow).unwrap_err().message.contains("深すぎ"));
        let deep_block: String = (0..MAX_DEPTH + 2)
            .map(|i| format!("{}k{i}:\n", " ".repeat(i)))
            .collect();
        assert!(parse(&deep_block).unwrap_err().message.contains("深すぎ"));
        let ok_block: String = (0..10).map(|i| format!("{}k{i}:\n", " ".repeat(i))).collect();
        assert!(parse(&ok_block).is_ok());
    }

    /// 壊れた入力でパニックしないこと。依存を使わない簡単な疑似乱数で、記号の多い入力を大量に試す。
    #[test]
    fn never_panics_on_garbage() {
        let alphabet: Vec<char> = "ab :-#|>[]{},'\"\\\n\t &*!~あ0.".chars().collect();
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let mut lengths = std::collections::HashSet::new();
        for _ in 0..20_000 {
            let len = (next() % 40) as usize;
            lengths.insert(len);
            let s: String = (0..len)
                .map(|_| alphabet[(next() % alphabet.len() as u64) as usize])
                .collect();
            let _ = parse(&s);
            let _ = frontmatter(&s);
        }
        assert_eq!(lengths.len(), 40, "inputs should vary in length");
    }

    #[test]
    fn extracts_frontmatter() {
        let md = "---\nname: x\n---\n# 本文\n";
        assert_eq!(frontmatter(md), Some(("name: x\n", "# 本文\n")));
        assert_eq!(frontmatter("# no frontmatter\n"), None);
        assert_eq!(frontmatter("---\nname: x\n"), None);
        assert_eq!(
            frontmatter("\u{feff}---\r\nname: x\r\n---\r\n").map(|f| f.0),
            Some("name: x\r\n")
        );
    }
}
