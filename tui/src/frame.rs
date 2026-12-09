// SPDX-License-Identifier: AGPL-3.0-only

//! 画面1枚分の文字の格子。描画はすべてここに書き込み、端末（ANSI）と SVG はこれを変換して出す。

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

/// 配色。モックと同じ暗い背景。
pub mod palette {
    use super::Rgb;
    pub const BG: Rgb = Rgb(0x0d, 0x11, 0x17);
    pub const PANEL: Rgb = Rgb(0x15, 0x1b, 0x23);
    pub const TEXT: Rgb = Rgb(0xe6, 0xed, 0xf3);
    pub const MUTED: Rgb = Rgb(0x8b, 0x94, 0x9e);
    pub const DIM: Rgb = Rgb(0x48, 0x50, 0x5a);
    pub const BORDER: Rgb = Rgb(0x30, 0x36, 0x3d);
    pub const RUN: Rgb = Rgb(0xf5, 0xa5, 0x24);
    pub const OK: Rgb = Rgb(0x56, 0xd3, 0x64);
    pub const NG: Rgb = Rgb(0xff, 0x7b, 0x72);
    pub const SELECT: Rgb = Rgb(0x58, 0xa6, 0xff);
    pub const OPUS: Rgb = Rgb(0xff, 0xc4, 0x6b);
    pub const FABLE: Rgb = Rgb(0xd2, 0xa8, 0xff);
    pub const SONNET: Rgb = Rgb(0x79, 0xc0, 0xff);
    pub const HAIKU: Rgb = Rgb(0x7e, 0xe2, 0xb8);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Style {
    pub fg: Rgb,
    pub bg: Rgb,
    pub bold: bool,
    /// 実行中を表す点滅。SVG ではアニメーション、端末では明滅属性にする。
    pub pulse: bool,
}

impl Style {
    pub const fn fg(fg: Rgb) -> Style {
        Style {
            fg,
            bg: palette::BG,
            bold: false,
            pulse: false,
        }
    }
    pub const fn bold(self) -> Style {
        Style { bold: true, ..self }
    }
    pub const fn on(self, bg: Rgb) -> Style {
        Style { bg, ..self }
    }
    pub const fn pulse(self) -> Style {
        Style { pulse: true, ..self }
    }
}

impl Default for Style {
    fn default() -> Style {
        Style::fg(palette::TEXT)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cell {
    Char(char, Style),
    /// 全角文字の右半分。直前のセルが文字本体を持つ。
    Cont(Style),
}

impl Cell {
    pub fn style(&self) -> Style {
        match self {
            Cell::Char(_, s) | Cell::Cont(s) => *s,
        }
    }
}

/// 端末での表示幅。依存を持たないため、東アジアの全角と絵文字の主な範囲だけを2として扱う。
pub fn char_width(c: char) -> usize {
    let u = c as u32;
    if u < 0x20 || (0x7f..0xa0).contains(&u) {
        return 0;
    }
    let wide = matches!(u,
        0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF |
        0xA000..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 |
        0xFFE0..=0xFFE6 | 0x1F300..=0x1F64F | 0x1F900..=0x1F9FF | 0x20000..=0x3FFFD);
    if wide { 2 } else { 1 }
}

pub fn str_width(s: &str) -> usize {
    s.chars().map(char_width).sum()
}

/// 表示幅 `max` に収まるよう切り詰める。切ったときは末尾を「…」にする。
pub fn truncate(s: &str, max: usize) -> String {
    if str_width(s) <= max {
        return s.to_owned();
    }
    if max == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut w = 0;
    for c in s.chars() {
        let cw = char_width(c);
        if w + cw > max - 1 {
            break;
        }
        out.push(c);
        w += cw;
    }
    out.push('…');
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    cells: Vec<Cell>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl Rect {
    pub fn inner(self) -> Rect {
        Rect {
            x: self.x + 1,
            y: self.y + 1,
            w: self.w.saturating_sub(2),
            h: self.h.saturating_sub(2),
        }
    }
}

impl Frame {
    pub fn new(width: usize, height: usize) -> Frame {
        Frame {
            width,
            height,
            cells: vec![Cell::Char(' ', Style::default()); width * height],
        }
    }

    pub fn cell(&self, x: usize, y: usize) -> Cell {
        self.cells[y * self.width + x]
    }

    pub fn rows(&self) -> impl Iterator<Item = &[Cell]> {
        self.cells.chunks(self.width)
    }

    fn set(&mut self, x: usize, y: usize, cell: Cell) {
        if x < self.width && y < self.height {
            // 全角の片割れを壊すときは、相方を空白に戻す。
            match self.cells[y * self.width + x] {
                Cell::Cont(s) if x > 0 => self.cells[y * self.width + x - 1] = Cell::Char(' ', s),
                Cell::Char(c, s) if char_width(c) == 2 && x + 1 < self.width => {
                    self.cells[y * self.width + x + 1] = Cell::Char(' ', s)
                }
                _ => {}
            }
            self.cells[y * self.width + x] = cell;
        }
    }

    pub fn fill(&mut self, r: Rect, style: Style) {
        for y in r.y..(r.y + r.h).min(self.height) {
            for x in r.x..(r.x + r.w).min(self.width) {
                self.set(x, y, Cell::Char(' ', style));
            }
        }
    }

    /// `x` から `max_w` 列までに文字列を書く。書いた幅を返す。背景は既存のものを保つ。
    pub fn text(&mut self, x: usize, y: usize, max_w: usize, s: &str, style: Style) -> usize {
        if y >= self.height {
            return 0;
        }
        let mut cx = x;
        let end = (x + max_w).min(self.width);
        for c in s.chars() {
            let w = char_width(c);
            if w == 0 {
                continue;
            }
            if cx + w > end {
                break;
            }
            let bg = self.cell(cx, y).style().bg;
            let st = Style { bg, ..style };
            self.set(cx, y, Cell::Char(c, st));
            if w == 2 {
                self.set(cx + 1, y, Cell::Cont(st));
            }
            cx += w;
        }
        cx - x
    }

    /// 角の丸い枠。
    pub fn border(&mut self, r: Rect, style: Style) {
        if r.w < 2 || r.h < 2 {
            return;
        }
        let (x2, y2) = (r.x + r.w - 1, r.y + r.h - 1);
        for x in r.x + 1..x2 {
            self.text(x, r.y, 1, "─", style);
            self.text(x, y2, 1, "─", style);
        }
        for y in r.y + 1..y2 {
            self.text(r.x, y, 1, "│", style);
            self.text(x2, y, 1, "│", style);
        }
        self.text(r.x, r.y, 1, "╭", style);
        self.text(x2, r.y, 1, "╮", style);
        self.text(r.x, y2, 1, "╰", style);
        self.text(x2, y2, 1, "╯", style);
    }

    /// テキストだけを取り出す（テストで中身を確かめるため）。
    pub fn to_plain(&self) -> String {
        let mut out = String::new();
        for row in self.rows() {
            let line: String = row
                .iter()
                .filter_map(|c| match c {
                    Cell::Char(ch, _) => Some(*ch),
                    Cell::Cont(_) => None,
                })
                .collect();
            out.push_str(line.trim_end());
            out.push('\n');
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_widths() {
        assert_eq!(str_width("abc"), 3);
        assert_eq!(str_width("日本語"), 6);
        assert_eq!(str_width("✓ ◐ ↻"), 5);
        assert_eq!(str_width("ｱ"), 1); // 半角カナ
    }

    #[test]
    fn truncates_by_display_width() {
        assert_eq!(truncate("hello", 5), "hello");
        assert_eq!(truncate("hello world", 6), "hello…");
        assert_eq!(truncate("日本語テキスト", 7), "日本語…");
        assert_eq!(truncate("abc", 0), "");
    }

    #[test]
    fn writes_wide_text_and_clips() {
        let mut f = Frame::new(6, 1);
        assert_eq!(f.text(0, 0, 6, "aあいう", Style::default()), 5);
        assert_eq!(f.to_plain(), "aあい\n");
        assert!(matches!(f.cell(2, 0), Cell::Cont(_)));
    }

    #[test]
    fn overwriting_half_a_wide_char_clears_the_other_half() {
        let mut f = Frame::new(4, 1);
        f.text(0, 0, 4, "あい", Style::default());
        f.text(1, 0, 1, "x", Style::default());
        assert_eq!(f.to_plain(), " xい\n");
    }

    #[test]
    fn draws_a_border() {
        let mut f = Frame::new(4, 3);
        f.border(Rect { x: 0, y: 0, w: 4, h: 3 }, Style::default());
        assert_eq!(f.to_plain(), "╭──╮\n│  │\n╰──╯\n");
    }
}
