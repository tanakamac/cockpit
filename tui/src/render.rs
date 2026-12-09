// SPDX-License-Identifier: AGPL-3.0-only

//! 画面の状態から1枚のフレームを描く純粋関数。端末にも SVG にもこの結果を使う。

use crate::app::{App, Mode};
use crate::frame::{Frame, Rect, Rgb, Style, palette as P, str_width, truncate};
use crate::model::{Node, SessionGraph, Status};
use std::path::Path;

const GAP: usize = 1;
const COLLAPSED_W: usize = 4;
const NORMAL_W: usize = 34;
const ACTIVE_MIN_W: usize = 48;
const BOTTOM_H: usize = 5;
const NODE_MIN_W: usize = 18;
/// 並べきれないノードの数「+N」の幅。
const MORE_W: usize = 4;

pub fn render(app: &App, now_ms: u64, width: usize, height: usize) -> Frame {
    let mut f = Frame::new(width, height);
    if width < 20 || height < 10 {
        f.text(0, 0, width, "画面が小さすぎます", Style::fg(P::MUTED));
        return f;
    }
    header(&mut f, app);
    let main = Rect {
        x: 1,
        y: 2,
        w: width - 2,
        h: height - 3 - BOTTOM_H,
    };
    if app.graphs.is_empty() {
        empty(&mut f, main, &app.socket);
    } else {
        lanes(&mut f, app, main, now_ms);
    }
    bottom(
        &mut f,
        app,
        Rect {
            x: 1,
            y: height - BOTTOM_H - 1,
            w: width - 2,
            h: BOTTOM_H,
        },
        now_ms,
    );
    f
}

fn status_style(s: Status) -> (&'static str, Style) {
    match s {
        Status::Running => ("◐", Style::fg(P::RUN).pulse()),
        Status::Done => ("✓", Style::fg(P::OK)),
        Status::Failed => ("✕", Style::fg(P::NG)),
    }
}

fn status_text(s: Status) -> &'static str {
    match s {
        Status::Running => "実行中",
        Status::Done => "完了",
        Status::Failed => "NG",
    }
}

fn clock(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

fn session_title(g: &SessionGraph) -> String {
    let dir = Path::new(&g.cwd).file_name().and_then(|n| n.to_str()).unwrap_or("");
    if dir.is_empty() {
        crate::event::short(&g.id).to_owned()
    } else {
        dir.to_owned()
    }
}

/// モデル名から、表示名と色。
fn model_badge(model: &str) -> (String, Rgb) {
    let lower = model.to_ascii_lowercase();
    for (key, name, color) in [
        ("opus", "Opus", P::OPUS),
        ("fable", "Fable", P::FABLE),
        ("mythos", "Mythos", P::FABLE),
        ("sonnet", "Sonnet", P::SONNET),
        ("haiku", "Haiku", P::HAIKU),
    ] {
        if lower.contains(key) {
            // claude-sonnet-5-5 → Sonnet 5.5
            let version: Vec<&str> = lower
                .split(key)
                .nth(1)
                .unwrap_or("")
                .split(['-', '.'])
                .filter(|p| p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty())
                .take(2)
                .collect();
            let label = if version.is_empty() {
                name.to_owned()
            } else {
                format!("{name} {}", version.join("."))
            };
            return (label, color);
        }
    }
    (truncate(model, 12), P::MUTED)
}

fn header(f: &mut Frame, app: &App) {
    let running = app
        .graphs
        .iter()
        .filter(|g| !g.ended && g.status() == Status::Running)
        .count();
    let mut x = 1;
    x += f.text(x, 0, 10, "cockpit", Style::fg(P::TEXT).bold());
    x += 2;
    f.text(
        x,
        0,
        60,
        &format!("セッション {} · 実行中 {}", app.graphs.len(), running),
        Style::fg(P::MUTED),
    );
    let mut x = f.width.saturating_sub(43);
    for (name, color) in [
        ("Opus", P::OPUS),
        ("Fable", P::FABLE),
        ("Sonnet", P::SONNET),
        ("Haiku", P::HAIKU),
    ] {
        x += f.text(x, 0, 10, "■ ", Style::fg(color));
        x += f.text(x, 0, 10, name, Style::fg(P::MUTED)) + 2;
    }
}

fn empty(f: &mut Frame, r: Rect, socket: &str) {
    let lines = [
        "まだセッションがありません。".to_owned(),
        String::new(),
        "cockpit-bridge を入れて Claude Code を起動すると、ここに並びます：".to_owned(),
        "  claude --plugin-dir <cockpit>/mod/cockpit-bridge".to_owned(),
        String::new(),
        format!("待ち受け中のソケット: {socket}"),
    ];
    let top = r.y + r.h.saturating_sub(lines.len()) / 2;
    for (i, line) in lines.iter().enumerate() {
        let w = str_width(line);
        f.text(
            r.x + r.w.saturating_sub(w) / 2,
            top + i,
            r.w,
            line,
            Style::fg(if i == 0 { P::TEXT } else { P::MUTED }),
        );
    }
}

/// 各レーンの幅を決める。選択中が最優先で、入りきらなければ他を縮める。
pub fn lane_widths(n: usize, active: usize, collapsed: &[bool], total: usize) -> Vec<usize> {
    let mut wide: Vec<bool> = (0..n).map(|i| i == active || !collapsed[i]).collect();
    loop {
        let others = (0..n).filter(|&i| i != active);
        let used: usize = others
            .clone()
            .map(|i| if wide[i] { NORMAL_W } else { COLLAPSED_W })
            .sum::<usize>()
            + GAP * n.saturating_sub(1);
        if total >= used + ACTIVE_MIN_W || !others.clone().any(|i| wide[i]) {
            let active_w = total.saturating_sub(used).max(COLLAPSED_W);
            return (0..n)
                .map(|i| {
                    if i == active {
                        active_w
                    } else if wide[i] {
                        NORMAL_W
                    } else {
                        COLLAPSED_W
                    }
                })
                .collect();
        }
        // 選択中から最も遠いものから縮める。
        let far = others
            .filter(|&i| wide[i])
            .max_by_key(|&i| i.abs_diff(active))
            .expect("some wide");
        wide[far] = false;
    }
}

fn lanes(f: &mut Frame, app: &App, r: Rect, now_ms: u64) {
    let active = app.active_index().unwrap_or(0);
    let collapsed: Vec<bool> = app.graphs.iter().map(|g| app.collapsed.contains(&g.id)).collect();
    let widths = lane_widths(app.graphs.len(), active, &collapsed, r.w);
    let mut x = r.x;
    for (i, (g, w)) in app.graphs.iter().zip(widths).enumerate() {
        let lane = Rect {
            x,
            y: r.y,
            w: w.min(r.x + r.w - x),
            h: r.h,
        };
        if w <= COLLAPSED_W {
            collapsed_lane(f, g, lane);
        } else {
            let selected = (i == active).then(|| app.selected_node(g));
            open_lane(f, g, lane, i == active, selected, now_ms);
        }
        x += w + GAP;
        if x >= r.x + r.w {
            break;
        }
    }
}

fn collapsed_lane(f: &mut Frame, g: &SessionGraph, r: Rect) {
    f.border(r, Style::fg(P::BORDER));
    let (sym, st) = status_style(g.status());
    f.text(r.x + 1, r.y + 1, 2, sym, st);
    // 縦書き：1行に1文字。
    for (y, c) in (r.y + 3..r.y + r.h - 1).zip(session_title(g).chars()) {
        f.text(r.x + 1, y, 2, &c.to_string(), Style::fg(P::TEXT));
    }
}

fn open_lane(f: &mut Frame, g: &SessionGraph, r: Rect, active: bool, selected: Option<usize>, now_ms: u64) {
    f.border(
        r,
        if active {
            Style::fg(P::SELECT).bold()
        } else {
            Style::fg(P::BORDER)
        },
    );
    let inner = r.inner();
    let (sym, st) = status_style(g.status());
    let state = if g.ended {
        "終了".to_owned()
    } else {
        status_text(g.status()).to_owned()
    };
    let mut x = inner.x + 1;
    x += f.text(x, inner.y, 2, sym, st) + 1;
    let elapsed = clock(now_ms.saturating_sub(g.started_ms));
    let title_w = inner.w.saturating_sub(4 + str_width(&elapsed));
    f.text(
        x,
        inner.y,
        title_w,
        &truncate(&session_title(g), title_w),
        Style::fg(P::TEXT).bold(),
    );
    f.text(
        inner.x + inner.w - 1 - str_width(&elapsed),
        inner.y,
        8,
        &elapsed,
        Style::fg(P::MUTED),
    );
    f.text(
        inner.x + 1,
        inner.y + 1,
        inner.w - 2,
        &format!("{} · {state}", crate::event::short(&g.id)),
        Style::fg(P::MUTED),
    );
    for xx in inner.x..inner.x + inner.w {
        f.text(xx, inner.y + 2, 1, "─", Style::fg(P::BORDER));
    }
    let area = Rect {
        x: inner.x + 1,
        y: inner.y + 3,
        w: inner.w - 2,
        h: inner.h.saturating_sub(3),
    };
    graph(f, g, area, selected, now_ms);
}

fn node_height(n: &Node) -> usize {
    if n.rounds.len() > 1 { 7 } else { 6 }
}

fn graph(f: &mut Frame, g: &SessionGraph, r: Rect, selected: Option<usize>, now_ms: u64) {
    let heights: Vec<usize> = g
        .rows
        .iter()
        .map(|row| row.iter().map(|&i| node_height(&g.nodes[i])).max().unwrap_or(6))
        .collect();
    // 選択中のノード（なければ最後の段）が見えるように、上から何段とばすか決める。
    let focus_row = selected
        .and_then(|s| g.rows.iter().position(|row| row.contains(&s)))
        .unwrap_or(g.rows.len() - 1);
    let mut first = 0;
    while first < focus_row && heights[first..=focus_row].iter().sum::<usize>() + (focus_row - first) > r.h {
        first += 1;
    }
    let mut y = r.y;
    if first > 0 {
        f.text(r.x, y, r.w, &format!("↑ ほか {first} 段"), Style::fg(P::MUTED));
        y += 1;
    }
    for (ri, row) in g.rows.iter().enumerate().skip(first) {
        let h = heights[ri];
        if y + h > r.y + r.h {
            f.text(
                r.x,
                (r.y + r.h).saturating_sub(1),
                r.w,
                &format!("↓ ほか {} 段", g.rows.len() - ri),
                Style::fg(P::MUTED),
            );
            break;
        }
        // 最低幅を割るなら、右端に「+N」を残して並べる数を減らす。
        let avail = |shown: usize| {
            if shown < row.len() {
                r.w.saturating_sub(MORE_W)
            } else {
                r.w
            }
        };
        let mut shown = row.len();
        while shown > 1 && (avail(shown) + GAP) / shown < NODE_MIN_W + GAP {
            shown -= 1;
        }
        let bw = (avail(shown) + GAP) / shown - GAP;
        if row.len() > 1 {
            f.text(
                r.x,
                y.saturating_sub(1),
                12,
                &format!("並列 ×{}", row.len()),
                Style::fg(P::MUTED),
            );
        }
        for (k, &ni) in row.iter().take(shown).enumerate() {
            let bx = r.x + k * (bw + GAP);
            node(
                f,
                &g.nodes[ni],
                Rect { x: bx, y, w: bw, h },
                selected == Some(ni),
                now_ms,
            );
        }
        if shown < row.len() {
            let bx = r.x + shown * (bw + GAP);
            f.text(
                bx,
                y + h / 2,
                MORE_W,
                &format!("+{}", row.len() - shown),
                Style::fg(P::MUTED),
            );
        }
        y += h;
        // 次の段へのつなぎ線。次の段が動いていれば色を付けて点滅させる。
        if let Some(next) = g.rows.get(ri + 1) {
            if y < r.y + r.h {
                let live = next.iter().any(|&i| g.nodes[i].status() == Status::Running);
                let st = if live {
                    Style::fg(P::RUN).pulse()
                } else {
                    Style::fg(P::BORDER)
                };
                f.text(r.x + r.w / 2, y, 1, "│", st);
            }
            y += 1;
        }
    }
}

fn node(f: &mut Frame, n: &Node, r: Rect, selected: bool, now_ms: u64) {
    let status = n.status();
    let border = if selected {
        Style::fg(P::SELECT).bold()
    } else {
        match status {
            Status::Running => Style::fg(P::RUN).pulse(),
            Status::Failed => Style::fg(P::NG),
            Status::Done => Style::fg(P::BORDER),
        }
    };
    f.border(r, border);
    let x = r.x + 2;
    let w = r.w.saturating_sub(4);
    let mut y = r.y + 1;

    if n.rounds.len() > 1 {
        let (_, st) = status_style(status);
        let head = format!("↻ ×{} ", n.rounds.len());
        let mut cx = x + f.text(x, y, w, &head, Style { pulse: false, ..st }.bold());
        let hist: Vec<(String, Style)> = n
            .rounds
            .iter()
            .enumerate()
            .map(|(i, rd)| {
                let (sym, st) = status_style(rd.status);
                (format!("R{}{sym} ", i + 1), st)
            })
            .collect();
        // 入りきらなければ古い周回を省く。
        let avail = (x + w).saturating_sub(cx);
        let mut start = 0;
        while start < hist.len()
            && hist[start..].iter().map(|(s, _)| str_width(s)).sum::<usize>() + if start > 0 { 2 } else { 0 } > avail
        {
            start += 1;
        }
        if start > 0 {
            cx += f.text(cx, y, 2, "… ", Style::fg(P::MUTED));
        }
        for (s, st) in &hist[start..] {
            cx += f.text(cx, y, (x + w).saturating_sub(cx), s, *st);
        }
        y += 1;
    }

    // 1行目：名前とモデル
    let (model, mcolor) = match n.model.as_deref() {
        Some(m) => model_badge(m),
        None if n.is_main() => (String::new(), P::MUTED),
        None => ("model ?".to_owned(), P::DIM),
    };
    let name = if n.is_main() {
        "main".to_owned()
    } else {
        n.label.clone()
    };
    // 名前が6列も残らないほど狭ければ、モデル名は下の詳細欄に任せる。
    let mw = if str_width(&model) + 1 + 6 <= w {
        str_width(&model)
    } else {
        0
    };
    let name_w = if mw > 0 { w - mw - 1 } else { w };
    f.text(x, y, name_w, &truncate(&name, name_w), Style::fg(P::TEXT).bold());
    if mw > 0 {
        f.text(x + w - mw, y, mw, &model, Style::fg(mcolor));
    }
    // 2行目：説明
    let desc = if n.is_main() {
        "メインセッション（オーケストレーター）".to_owned()
    } else if n.description.is_empty() {
        "—".to_owned()
    } else {
        n.description.clone()
    };
    f.text(x, y + 1, w, &truncate(&desc, w), Style::fg(P::MUTED));
    // 3行目：状態と経過時間
    let round = n.current();
    let elapsed = round.ended_ms.unwrap_or(now_ms).saturating_sub(round.started_ms);
    let (sym, st) = status_style(status);
    let line = if n.is_main() && status == Status::Done {
        format!("{sym} 待機中")
    } else {
        format!("{sym} {} {}", status_text(status), clock(elapsed))
    };
    f.text(
        x,
        y + 2,
        w,
        &line,
        if n.is_main() && status == Status::Done {
            Style::fg(P::MUTED)
        } else {
            st
        },
    );
    // 4行目：ハーネス（この周回で実行したツール）。新しいものを右に。
    let mut chips: Vec<(String, Style)> = Vec::new();
    let mut used = 0;
    for t in round.tools.iter().rev() {
        let (sym, st) = status_style(t.status);
        let chip = format!("{sym}{} ", t.tool);
        let cw = str_width(&chip);
        if used + cw > w {
            break;
        }
        used += cw;
        chips.push((chip, st));
    }
    if chips.is_empty() {
        f.text(x, y + 3, w, "ツール実行なし", Style::fg(P::DIM));
    } else {
        let mut cx = x;
        for (chip, st) in chips.iter().rev() {
            cx += f.text(cx, y + 3, (x + w).saturating_sub(cx), chip, *st);
        }
    }
}

fn bottom(f: &mut Frame, app: &App, r: Rect, now_ms: u64) {
    let typing = matches!(app.mode, Mode::Input(_));
    f.border(r, Style::fg(if typing { P::SELECT } else { P::BORDER }));
    let x = r.x + 2;
    let w = r.w.saturating_sub(4);
    let Some(g) = app.active_graph() else {
        f.text(x, r.y + 1, w, "q 終了", Style::fg(P::MUTED));
        return;
    };
    // 選択中のノードの詳細
    let n = &g.nodes[app.selected_node(g)];
    let (sym, st) = status_style(n.status());
    let mut cx = x + f.text(x, r.y + 1, w, "選択中 ", Style::fg(P::MUTED));
    cx += f.text(
        cx,
        r.y + 1,
        w,
        if n.is_main() { "main" } else { &n.label },
        Style::fg(P::TEXT).bold(),
    ) + 1;
    if let Some(m) = &n.model {
        let (label, color) = model_badge(m);
        cx += f.text(cx, r.y + 1, w, &label, Style::fg(color)) + 1;
    }
    cx += f.text(cx, r.y + 1, w, sym, st) + 1;
    let tools = n.current().tools.len();
    let failed = n.current().tools.iter().filter(|t| t.status == Status::Failed).count();
    let rounds = if n.rounds.len() > 1 {
        format!(" · {} 周目", n.rounds.len())
    } else {
        String::new()
    };
    let elapsed = n
        .current()
        .ended_ms
        .unwrap_or(now_ms)
        .saturating_sub(n.current().started_ms);
    let state = if n.is_main() && n.status() == Status::Done {
        "待機中"
    } else {
        status_text(n.status())
    };
    let detail = format!("{state}{rounds} · ツール {tools} 回（NG {failed}）· {}", clock(elapsed));
    f.text(cx, r.y + 1, (x + w).saturating_sub(cx), &detail, Style::fg(P::MUTED));
    // 送った文
    let last = app.sent.get(&g.id).and_then(|v| v.last());
    let line = match last {
        Some(t) => format!("送信済み → {t}"),
        None => format!("{} への送信はまだありません", session_title(g)),
    };
    f.text(x, r.y + 2, w, &truncate(&line, w), Style::fg(P::MUTED));
    // 入力欄
    match &app.mode {
        Mode::Input(buf) => {
            let mut cx = x + f.text(x, r.y + 3, 2, "› ", Style::fg(P::SELECT).bold());
            let hint = "Enter 送信 · Esc 取消";
            let room = w.saturating_sub(str_width(hint) + 4);
            let shown = tail(buf, room);
            cx += f.text(cx, r.y + 3, room, &shown, Style::fg(P::TEXT));
            f.text(cx, r.y + 3, 1, "▏", Style::fg(P::SELECT).pulse());
            f.text(x + w - str_width(hint), r.y + 3, w, hint, Style::fg(P::MUTED));
        }
        Mode::Normal => {
            let hint = app.notice.clone().unwrap_or_else(|| {
                "Enter このセッションに送る · ←→ セッション · ↑↓ ノード · c 他を縮小 · q 終了".to_owned()
            });
            f.text(x, r.y + 3, w, &truncate(&hint, w), Style::fg(P::MUTED));
        }
    }
}

/// 入力中の文が長いときは末尾を見せる。
fn tail(s: &str, max: usize) -> String {
    let mut w = 0;
    let mut chars: Vec<char> = Vec::new();
    for c in s.chars().rev() {
        let cw = crate::frame::char_width(c);
        if w + cw > max {
            break;
        }
        w += cw;
        chars.push(c);
    }
    chars.into_iter().rev().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Key;
    use crate::fixtures;

    #[test]
    fn lane_widths_prioritise_the_active_lane() {
        assert_eq!(lane_widths(1, 0, &[false], 100), [100]);
        // 入りきる：他は通常幅
        assert_eq!(lane_widths(3, 1, &[false; 3], 140), [34, 70, 34]);
        // 入りきらない：選択中から遠い順に縮む
        assert_eq!(lane_widths(3, 0, &[false; 3], 100), [60, 34, 4]);
        // 手で縮めたもの
        assert_eq!(lane_widths(2, 0, &[false, true], 100), [95, 4]);
    }

    #[test]
    fn model_badges_read_family_and_version() {
        assert_eq!(model_badge("claude-sonnet-5-5"), ("Sonnet 5.5".into(), P::SONNET));
        assert_eq!(model_badge("haiku"), ("Haiku".into(), P::HAIKU));
        assert_eq!(model_badge("claude-fable-5-2").0, "Fable 5.2");
        assert_eq!(model_badge("gpt-x").1, P::MUTED);
    }

    #[test]
    fn renders_the_sample_sessions() {
        let (app, now) = fixtures::sample_app();
        let text = render(&app, now, 140, 44).to_plain();
        for needle in [
            "cockpit",
            "セッション 2",
            "↻ ×4",
            "R4◐",
            "並列 ×2",
            "選択中",
            "✕Bash",
            "Sonnet 5.5",
        ] {
            assert!(text.contains(needle), "missing {needle:?} in:\n{text}");
        }
    }

    #[test]
    fn renders_input_mode_and_empty_state() {
        let (mut app, now) = fixtures::sample_app();
        app.handle(Key::Enter);
        for c in "テストを直して".chars() {
            app.handle(Key::Char(c));
        }
        let text = render(&app, now, 140, 44).to_plain();
        assert!(text.contains("› テストを直して"), "{text}");

        let empty = render(&crate::app::App::new("/tmp/c.sock"), 0, 100, 30).to_plain();
        assert!(empty.contains("まだセッションがありません"));
        assert!(empty.contains("/tmp/c.sock"));
    }

    #[test]
    fn narrow_and_tiny_screens_do_not_panic() {
        let (app, now) = fixtures::sample_app();
        for (w, h) in [(20, 10), (40, 12), (60, 20), (80, 24), (200, 60), (5, 5)] {
            let f = render(&app, now, w, h);
            assert_eq!((f.width, f.height), (w, h));
        }
    }
}
