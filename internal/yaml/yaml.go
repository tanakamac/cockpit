// SPDX-License-Identifier: AGPL-3.0-only

// Package yaml は frontmatter に使う範囲だけの YAML を読む。
//
// 外のライブラリに替えたくなったら、このパッケージの Parse と Frontmatter の中身だけを
// 差し替えればよい（呼び出し側は下の値の形しか見ない）。
//
// 値は nil・bool・float64・string・[]any・Object のどれか。マッピングは書かれた順を保つ。
//
// 読めるもの：ブロックのマッピングと列、列の中のマッピング、[a, b] と {k: v} のフロー表記、
// 引用符つき文字列、| と > のブロックスカラー、真偽値・null・数値、# コメント。
// 読めないもの：アンカーとエイリアス、タグ、複数ドキュメント、複数行のフロー表記。
package yaml

import (
	"fmt"
	"math"
	"strconv"
	"strings"
	"unicode"
	"unicode/utf8"
)

// Field はマッピングの1項目。
type Field struct {
	Key   string
	Value any
}

// Object は書かれた順を保つマッピング。
type Object []Field

// Get はキーの値。なければ nil と false。
func (o Object) Get(key string) (any, bool) {
	for _, f := range o {
		if f.Key == key {
			return f.Value, true
		}
	}
	return nil, false
}

// Error は読めなかった理由と行番号。
type Error struct {
	// Line は1始まりの行番号（frontmatter の中での位置）。
	Line    int
	Message string
}

func (e *Error) Error() string { return fmt.Sprintf("%d 行目: %s", e.Line, e.Message) }

func errAt(line int, format string, args ...any) *Error {
	return &Error{Line: line, Message: fmt.Sprintf(format, args...)}
}

const (
	// MaxBytes は受け付ける大きさの上限。frontmatter には十分で、悪意のある巨大な入力は読まない。
	MaxBytes = 256 * 1024
	// MaxDepth は入れ子の深さの上限（ブロックとフロー表記の合計）。
	MaxDepth = 64
)

// Frontmatter は Markdown の先頭の --- で囲まれた部分を取り出す。
// 返り値は（frontmatter の本文, それ以降の本文, あったか）。
func Frontmatter(markdown string) (string, string, bool) {
	text := strings.TrimPrefix(markdown, "\uFEFF")
	var rest string
	switch {
	case strings.HasPrefix(text, "---\n"):
		rest = text[4:]
	case strings.HasPrefix(text, "---\r\n"):
		rest = text[5:]
	default:
		return "", "", false
	}
	offset := 0
	for offset < len(rest) {
		end := strings.IndexByte(rest[offset:], '\n')
		var line string
		if end < 0 {
			line = rest[offset:]
		} else {
			line = rest[offset : offset+end+1]
		}
		trimmed := strings.TrimRight(line, "\r\n")
		if trimmed == "---" || trimmed == "..." {
			return rest[:offset], rest[offset+len(line):], true
		}
		offset += len(line)
	}
	return "", "", false
}

type line struct {
	no     int
	indent int
	// text はインデントを除いた内容（末尾の空白は除く）。
	text string
	// raw は行全体（末尾の空白は除く）。ブロックスカラーで深いインデントを残すのに使う。
	raw string
}

// Parse は YAML を読む。空の文書は空の Object。
func Parse(src string) (any, error) {
	if len(src) > MaxBytes {
		return nil, errAt(1, "%d バイトを超えています", MaxBytes)
	}
	var lines []line
	parts := strings.Split(src, "\n")
	if len(parts) > 0 && parts[len(parts)-1] == "" {
		parts = parts[:len(parts)-1]
	}
	for i, raw := range parts {
		raw = strings.TrimRightFunc(strings.TrimSuffix(raw, "\r"), unicode.IsSpace)
		indent := len(raw) - len(strings.TrimLeft(raw, " "))
		l := line{no: i + 1, indent: indent, text: raw[indent:], raw: raw}
		if strings.HasPrefix(l.text, "\t") {
			return nil, errAt(l.no, "インデントにタブは使えません")
		}
		lines = append(lines, l)
	}
	p := &parser{lines: lines}
	first, ok := p.nextContent(0)
	if !ok {
		return Object{}, nil
	}
	v, next, err := p.block(first, p.lines[first].indent)
	if err != nil {
		return nil, err
	}
	if i, ok := p.nextContent(next); ok {
		return nil, errAt(p.lines[i].no, "インデントが合いません")
	}
	return v, nil
}

type parser struct {
	lines []line
	depth int
}

func isBlankOrComment(text string) bool { return text == "" || text[0] == '#' }

// stripComment は引用符の外にある " #" 以降をコメントとして落とす。
func stripComment(s string) string {
	inSingle, inDouble := false, false
	for i := 0; i < len(s); i++ {
		switch b := s[i]; {
		case b == '\'' && !inDouble:
			inSingle = !inSingle
		case b == '"' && !inSingle && (i == 0 || s[i-1] != '\\'):
			inDouble = !inDouble
		case b == '#' && !inSingle && !inDouble && (i == 0 || s[i-1] == ' '):
			return strings.TrimRightFunc(s[:i], unicode.IsSpace)
		}
	}
	return s
}

// splitKey は "key: value" の区切り位置。引用符やフロー表記の中の ":" は見ない。
func splitKey(s string) (string, string, bool) {
	inSingle, inDouble, depth := false, false, 0
	for i := 0; i < len(s); i++ {
		b := s[i]
		switch {
		case b == '\'' && !inDouble:
			inSingle = !inSingle
		case b == '"' && !inSingle:
			inDouble = !inDouble
		case (b == '[' || b == '{') && !inSingle && !inDouble:
			depth++
		case (b == ']' || b == '}') && !inSingle && !inDouble:
			depth--
		case b == ':' && !inSingle && !inDouble && depth == 0 && (i+1 == len(s) || s[i+1] == ' '):
			return strings.TrimSpace(s[:i]), strings.TrimSpace(s[i+1:]), true
		}
	}
	return "", "", false
}

func isSeqItem(text string) bool { return text == "-" || strings.HasPrefix(text, "- ") }

func (p *parser) nextContent(from int) (int, bool) {
	for i := from; i < len(p.lines); i++ {
		if !isBlankOrComment(p.lines[i].text) {
			return i, true
		}
	}
	return 0, false
}

// block は start 行から、インデント indent のブロック（マッピングか列）を読む。
func (p *parser) block(start, indent int) (any, int, error) {
	p.depth++
	defer func() { p.depth-- }()
	if p.depth > MaxDepth {
		return nil, 0, errAt(p.lines[start].no, "入れ子が深すぎます")
	}
	if isSeqItem(p.lines[start].text) {
		return p.sequence(start, indent)
	}
	return p.mapping(start, indent)
}

func trimStart(s string) string { return strings.TrimLeftFunc(s, unicode.IsSpace) }

func (p *parser) sequence(start, indent int) (any, int, error) {
	items := []any{}
	i := start
	for {
		j, ok := p.nextContent(i)
		if !ok {
			return items, len(p.lines), nil
		}
		l := p.lines[j]
		if l.indent < indent {
			return items, j, nil
		}
		if l.indent > indent || !isSeqItem(l.text) {
			if l.indent == indent {
				return items, j, nil
			}
			return nil, 0, errAt(l.no, "列の要素のインデントが合いません")
		}
		after := trimStart(l.text[1:])
		content := stripComment(after)
		innerIndent := indent + (len(l.text) - len(after))
		switch {
		case content == "":
			// "-" だけの行：中身は次の行から。
			if k, ok := p.nextContent(j + 1); ok && p.lines[k].indent > indent {
				v, next, err := p.block(k, p.lines[k].indent)
				if err != nil {
					return nil, 0, err
				}
				items = append(items, v)
				i = next
			} else {
				items = append(items, nil)
				i = j + 1
			}
		case isSeqItem(content) || (hasKey(content) && !strings.ContainsAny(content[:1], "[{\"'")):
			// "- key: value" は、その位置から始まるマッピングとして読む（"- - a" は列の列）。
			p.lines[j] = line{no: l.no, indent: innerIndent, text: after, raw: l.raw}
			v, next, err := p.block(j, innerIndent)
			if err != nil {
				return nil, 0, err
			}
			items = append(items, v)
			i = next
		default:
			v, next, err := p.value(content, j, indent)
			if err != nil {
				return nil, 0, err
			}
			items = append(items, v)
			i = next
		}
	}
}

func hasKey(s string) bool {
	_, _, ok := splitKey(s)
	return ok
}

func (p *parser) mapping(start, indent int) (any, int, error) {
	entries := Object{}
	i := start
	for {
		j, ok := p.nextContent(i)
		if !ok {
			return entries, len(p.lines), nil
		}
		l := p.lines[j]
		if l.indent < indent {
			return entries, j, nil
		}
		if l.indent > indent {
			return nil, 0, errAt(l.no, "インデントが深すぎます")
		}
		if isSeqItem(l.text) {
			return entries, j, nil
		}
		k, rest, ok := splitKey(stripComment(l.text))
		if !ok {
			return nil, 0, errAt(l.no, "`キー: 値` の形ではありません")
		}
		key, err := scalarString(k, l.no)
		if err != nil {
			return nil, 0, err
		}
		if _, dup := entries.Get(key); dup {
			return nil, 0, errAt(l.no, "キー `%s` が重複しています", key)
		}
		var v any
		var next int
		if rest == "" {
			// 値が次の行から：深いインデント、または同じ深さの列（"key:\n- a" の書き方）。
			if k, ok := p.nextContent(j + 1); ok &&
				(p.lines[k].indent > indent || (p.lines[k].indent == indent && isSeqItem(p.lines[k].text))) {
				v, next, err = p.block(k, p.lines[k].indent)
				if err != nil {
					return nil, 0, err
				}
			} else {
				v, next = nil, j+1
			}
		} else {
			v, next, err = p.value(rest, j, indent)
			if err != nil {
				return nil, 0, err
			}
		}
		entries = append(entries, Field{Key: key, Value: v})
		i = next
	}
}

// value は1行に書かれた値。ブロックスカラーなら後続の行も読む。
func (p *parser) value(text string, at, indent int) (any, int, error) {
	no := p.lines[at].no
	if text[0] == '|' || text[0] == '>' {
		if chomp := text[1:]; strings.Trim(chomp, "-+") == "" {
			v, next := p.blockScalar(at, indent, text[0] == '>', chomp)
			return v, next, nil
		}
	}
	switch text[0] {
	case '&', '*', '!':
		return nil, 0, errAt(no, "アンカー・エイリアス・タグには対応していません")
	case '[', '{':
		f := &flow{s: text, line: no, depth: p.depth}
		v, err := f.value()
		if err != nil {
			return nil, 0, err
		}
		f.ws()
		if f.pos != len(f.s) {
			return nil, 0, errAt(no, "フロー表記の後ろに余分な文字があります")
		}
		return v, at + 1, nil
	}
	v, err := scalar(text, no)
	return v, at + 1, err
}

func (p *parser) blockScalar(at, indent int, folded bool, chomp string) (any, int) {
	var body []string
	blockIndent := -1
	i := at + 1
	for ; i < len(p.lines); i++ {
		l := p.lines[i]
		if l.text == "" {
			body = append(body, "")
			continue
		}
		if blockIndent < 0 {
			blockIndent = l.indent
		}
		if l.indent < blockIndent || l.indent <= indent {
			break
		}
		// ブロックの基準より深いインデントは、内容の一部として残す。
		body = append(body, l.raw[min(blockIndent, len(l.raw)):])
	}
	// 末尾の空行はブロックの外。
	trailing := 0
	for k := len(body) - 1; k >= 0 && body[k] == ""; k-- {
		trailing++
	}
	end := len(body) - trailing
	var sb strings.Builder
	for k, ln := range body[:end] {
		if k > 0 {
			prev := body[k-1]
			switch {
			case !folded, ln == "":
				// 折り返しでは、空行1つが改行1つになる。
				sb.WriteByte('\n')
			case prev != "":
				if strings.HasPrefix(ln, " ") || strings.HasPrefix(prev, " ") {
					sb.WriteByte('\n')
				} else {
					sb.WriteByte(' ')
				}
			}
		}
		sb.WriteString(ln)
	}
	text := sb.String()
	switch chomp {
	case "-":
	case "+":
		text += strings.Repeat("\n", trailing+1)
	default:
		if text != "" {
			text += "\n"
		}
	}
	return text, i - min(trailing, i-at-1)
}

// FormatNumber は数値を JSON と同じ書き方にする（整数なら小数点なし）。
func FormatNumber(n float64) string {
	if n == math.Trunc(n) && math.Abs(n) < 1e15 {
		return strconv.FormatInt(int64(n), 10)
	}
	return strconv.FormatFloat(n, 'g', -1, 64)
}

func scalarString(s string, line int) (string, error) {
	v, err := scalar(s, line)
	if err != nil {
		return "", err
	}
	switch v := v.(type) {
	case string:
		return v, nil
	case nil:
		return "null", nil
	case bool:
		return strconv.FormatBool(v), nil
	case float64:
		return FormatNumber(v), nil
	}
	return "", errAt(line, "キーに使えない値です")
}

func scalar(s string, line int) (any, error) {
	s = strings.TrimSpace(s)
	if strings.HasPrefix(s, `"`) {
		inner, ok := strings.CutSuffix(s[1:], `"`)
		if !ok {
			return nil, errAt(line, "`\"` が閉じていません")
		}
		var out strings.Builder
		for i := 0; i < len(inner); {
			r, size := utf8.DecodeRuneInString(inner[i:])
			i += size
			if r != '\\' {
				out.WriteString(string(r))
				continue
			}
			if i >= len(inner) {
				return nil, errAt(line, "`\\` で終わっています")
			}
			r, size = utf8.DecodeRuneInString(inner[i:])
			i += size
			switch r {
			case 'n':
				out.WriteByte('\n')
			case 't':
				out.WriteByte('\t')
			case '"', '\\', '/':
				out.WriteRune(r)
			default:
				out.WriteByte('\\')
				out.WriteString(string(r))
			}
		}
		return out.String(), nil
	}
	if strings.HasPrefix(s, "'") {
		inner, ok := strings.CutSuffix(s[1:], "'")
		if !ok {
			return nil, errAt(line, "`'` が閉じていません")
		}
		return strings.ReplaceAll(inner, "''", "'"), nil
	}
	switch s {
	case "", "~", "null", "Null", "NULL":
		return nil, nil
	case "true", "True", "TRUE":
		return true, nil
	case "false", "False", "FALSE":
		return false, nil
	}
	numeric, digit := true, false
	for i := 0; i < len(s); i++ {
		switch b := s[i]; {
		case b >= '0' && b <= '9':
			digit = true
		case b == '-' || b == '+' || b == '.' || b == 'e' || b == 'E':
		default:
			numeric = false
		}
	}
	if numeric && digit {
		if n, err := strconv.ParseFloat(s, 64); err == nil && !math.IsInf(n, 0) && !math.IsNaN(n) {
			return n, nil
		}
	}
	return s, nil
}

// flow は [a, b] と {k: v} を1行の中で読む。
type flow struct {
	s     string
	pos   int
	line  int
	depth int
}

func (f *flow) ws() {
	for f.pos < len(f.s) && f.s[f.pos] == ' ' {
		f.pos++
	}
}

func (f *flow) peek() byte {
	if f.pos < len(f.s) {
		return f.s[f.pos]
	}
	return 0
}

func (f *flow) value() (any, error) {
	f.ws()
	if c := f.peek(); c == '[' || c == '{' {
		f.depth++
		defer func() { f.depth-- }()
		if f.depth > MaxDepth {
			return nil, errAt(f.line, "入れ子が深すぎます")
		}
		return f.collection()
	}
	return f.atom(false)
}

func (f *flow) collection() (any, error) {
	if f.peek() == '[' {
		f.pos++
		items := []any{}
		for {
			f.ws()
			if f.peek() == ']' {
				f.pos++
				return items, nil
			}
			v, err := f.value()
			if err != nil {
				return nil, err
			}
			items = append(items, v)
			f.ws()
			switch f.peek() {
			case ',':
				f.pos++
			case ']':
			default:
				return nil, errAt(f.line, "`[` が閉じていません")
			}
		}
	}
	f.pos++
	entries := Object{}
	for {
		f.ws()
		if f.peek() == '}' {
			f.pos++
			return entries, nil
		}
		k, err := f.atom(true)
		if err != nil {
			return nil, err
		}
		var key string
		switch k := k.(type) {
		case string:
			key = k
		case nil:
			key = "null"
		case bool:
			key = strconv.FormatBool(k)
		case float64:
			key = FormatNumber(k)
		}
		f.ws()
		if f.peek() != ':' {
			return nil, errAt(f.line, "フロー表記のマッピングに `:` がありません")
		}
		f.pos++
		v, err := f.value()
		if err != nil {
			return nil, err
		}
		entries = append(entries, Field{Key: key, Value: v})
		f.ws()
		switch f.peek() {
		case ',':
			f.pos++
		case '}':
		default:
			return nil, errAt(f.line, "`{` が閉じていません")
		}
	}
}

// atom は引用符つき、またはプレーンな値。key なら ":" でも止まる。
func (f *flow) atom(key bool) (any, error) {
	f.ws()
	start := f.pos
	if q := f.peek(); q == '"' || q == '\'' {
		f.pos++
		for f.pos < len(f.s) {
			c := f.s[f.pos]
			f.pos++
			if c == '\\' && q == '"' {
				f.pos++
			} else if c == q {
				if q == '\'' && f.peek() == '\'' {
					f.pos++
					continue
				}
				return scalar(f.s[start:f.pos], f.line)
			}
		}
		return nil, errAt(f.line, "引用符が閉じていません")
	}
	for f.pos < len(f.s) {
		c := f.s[f.pos]
		if c == ',' || c == ']' || c == '}' || (key && c == ':') ||
			(c == ':' && f.pos+1 < len(f.s) && f.s[f.pos+1] == ' ') {
			break
		}
		f.pos++
	}
	return scalar(f.s[start:f.pos], f.line)
}
