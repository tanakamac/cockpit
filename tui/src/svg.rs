// SPDX-License-Identifier: AGPL-3.0-only

//! フレームを SVG にする。PR やドキュメントで画面を見せるため。実行中の点滅はアニメーションで再現する。

use crate::frame::{Cell, Frame, Rgb, Style, char_width};
use std::fmt::Write;

const CW: f64 = 9.0; // 1列の幅
const LH: f64 = 19.0; // 1行の高さ
const FONT: f64 = 15.0;
const PAD: f64 = 12.0;

fn hex(c: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2)
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

/// 同じ見た目で続く文字のかたまり。全角文字は位置がずれないよう1文字ずつにする。
struct Run {
    col: usize,
    cols: usize,
    text: String,
    style: Style,
}

/// 罫線の文字は、フォントによって行の間に隙間ができるので、文字ではなく線で描く。
fn box_path(c: char, x: f64, y: f64) -> Option<String> {
    let (l, r, cx) = (x, x + CW, x + CW / 2.0);
    let (t, b, cy) = (y, y + LH, y + LH / 2.0);
    let rad = 4.0;
    Some(match c {
        '─' => format!("M{l} {cy}H{r}"),
        '│' => format!("M{cx} {t}V{b}"),
        '╭' => format!("M{r} {cy}H{}Q{cx} {cy} {cx} {}V{b}", cx + rad, cy + rad),
        '╮' => format!("M{l} {cy}H{}Q{cx} {cy} {cx} {}V{b}", cx - rad, cy + rad),
        '╰' => format!("M{r} {cy}H{}Q{cx} {cy} {cx} {}V{t}", cx + rad, cy - rad),
        '╯' => format!("M{l} {cy}H{}Q{cx} {cy} {cx} {}V{t}", cx - rad, cy - rad),
        _ => return None,
    })
}

fn runs(row: &[Cell]) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for (x, cell) in row.iter().enumerate() {
        let Cell::Char(c, style) = *cell else { continue };
        if box_path(c, 0.0, 0.0).is_some() {
            continue;
        }
        let w = char_width(c);
        match out.last_mut() {
            Some(r)
                if w == 1 && r.style == style && r.col + r.cols == x && r.text.chars().all(|c| char_width(c) == 1) =>
            {
                r.text.push(c);
                r.cols += 1;
            }
            _ => out.push(Run {
                col: x,
                cols: w.max(1),
                text: c.to_string(),
                style,
            }),
        }
    }
    out
}

pub fn to_svg(f: &Frame) -> String {
    let width = f.width as f64 * CW + PAD * 2.0;
    let height = f.height as f64 * LH + PAD * 2.0;
    let mut s = String::new();
    let _ = write!(
        s,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}" role="img" aria-label="cockpit の画面">"#
    );
    s.push_str(r#"<style>@keyframes p{50%{opacity:.35}}.p{animation:p 1.2s ease-in-out infinite}text{font-family:"JetBrains Mono",Menlo,Consolas,"Noto Sans Mono CJK JP","Hiragino Sans",monospace;white-space:pre}</style>"#);
    let bg = f
        .rows()
        .next()
        .and_then(|r| r.first())
        .map(|c| c.style().bg)
        .unwrap_or(Rgb(0, 0, 0));
    let _ = write!(s, r#"<rect width="100%" height="100%" rx="8" fill="{}"/>"#, hex(bg));

    for (y, row) in f.rows().enumerate() {
        let ty = PAD + y as f64 * LH;
        // 背景：既定の背景と違う所だけ塗る。
        let mut x = 0;
        while x < row.len() {
            let b = row[x].style().bg;
            let start = x;
            while x < row.len() && row[x].style().bg == b {
                x += 1;
            }
            if b != bg {
                let _ = write!(
                    s,
                    r#"<rect x="{}" y="{ty}" width="{}" height="{LH}" fill="{}"/>"#,
                    PAD + start as f64 * CW,
                    (x - start) as f64 * CW,
                    hex(b)
                );
            }
        }
        for (x, cell) in row.iter().enumerate() {
            if let Cell::Char(c, st) = *cell
                && let Some(d) = box_path(c, PAD + x as f64 * CW, ty)
            {
                let _ = write!(
                    s,
                    r#"<path d="{d}" fill="none" stroke="{}" stroke-width="{}"{}/>"#,
                    hex(st.fg),
                    if st.bold { 1.6 } else { 1.1 },
                    if st.pulse { r#" class="p""# } else { "" }
                );
            }
        }
        for run in runs(row) {
            if run.text.trim().is_empty() {
                continue;
            }
            let st = run.style;
            let _ = write!(
                s,
                r#"<text x="{:.1}" y="{:.1}" font-size="{FONT}" fill="{}"{}{} textLength="{:.1}" lengthAdjust="spacingAndGlyphs">{}</text>"#,
                PAD + run.col as f64 * CW,
                ty + LH * 0.76,
                hex(st.fg),
                if st.bold { r#" font-weight="700""# } else { "" },
                if st.pulse { r#" class="p""# } else { "" },
                run.cols as f64 * CW,
                escape(&run.text),
            );
        }
    }
    s.push_str("</svg>\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{Style, palette};

    #[test]
    fn writes_text_runs_with_positions_and_styles() {
        let mut f = Frame::new(12, 2);
        f.text(0, 0, 12, "ab<", Style::fg(palette::OK).bold());
        f.text(4, 0, 12, "日本", Style::fg(palette::RUN).pulse());
        let svg = to_svg(&f);
        assert!(svg.starts_with("<svg "));
        assert!(svg.contains(r#"font-weight="700""#));
        assert!(svg.contains(">ab&lt;</text>"));
        // 全角は1文字ずつ、2列分の幅で置く。
        assert!(svg.contains(r#"textLength="18.0" lengthAdjust="spacingAndGlyphs">日</text>"#));
        assert!(svg.contains(r#"class="p""#));
        assert!(svg.trim_end().ends_with("</svg>"));
    }

    #[test]
    fn draws_box_characters_as_lines() {
        let mut f = Frame::new(3, 3);
        f.border(
            crate::frame::Rect { x: 0, y: 0, w: 3, h: 3 },
            Style::fg(palette::BORDER),
        );
        let svg = to_svg(&f);
        assert_eq!(svg.matches("<path ").count(), 8);
        assert!(!svg.contains("─</text>"));
    }

    #[test]
    fn paints_non_default_backgrounds() {
        let mut f = Frame::new(4, 1);
        f.fill(
            crate::frame::Rect { x: 1, y: 0, w: 2, h: 1 },
            Style::fg(palette::TEXT).on(palette::PANEL),
        );
        assert!(to_svg(&f).contains(&format!(r#"width="18" height="19" fill="{}""#, hex(palette::PANEL))));
    }
}
