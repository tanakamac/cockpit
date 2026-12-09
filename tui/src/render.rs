// SPDX-License-Identifier: AGPL-3.0-only

//! 画面の状態から1枚のフレームを描く純粋関数。端末にも SVG にもこの結果を使う。

use crate::app::{App, Mode};
use crate::defs::Role;
use crate::frame::{Frame, Rect, Rgb, Style, palette as P, str_width, truncate};
use crate::graph::{Block, Graph, Node, State, back_edges, layout, loop_count};

const GAP: usize = 1;
const COLLAPSED_W: usize = 4;
const NORMAL_W: usize = 34;
const ACTIVE_MIN_W: usize = 48;
const BOTTOM_H: usize = 5;
const NODE_MIN_W: usize = 18;
/// ノードの箱の高さ（枠を含む）。
const NODE_H: usize = 7;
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

fn state_style(s: State) -> (&'static str, Style) {
    match s {
        State::Idle => ("○", Style::fg(P::DIM)),
        State::Running => ("◐", Style::fg(P::RUN).pulse()),
        State::Done => ("✓", Style::fg(P::OK)),
        State::Failed => ("✕", Style::fg(P::NG)),
    }
}

fn state_text(s: State) -> &'static str {
    match s {
        State::Idle => "未実行",
        State::Running => "実行中",
        State::Done => "完了",
        State::Failed => "NG",
    }
}

fn clock(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

/// モデル名から、表示名と色。
pub fn model_badge(model: &str) -> (String, Rgb) {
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
                .filter(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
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
        .filter(|g| !g.ended && g.state() == State::Running)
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

fn collapsed_lane(f: &mut Frame, g: &Graph, r: Rect) {
    f.border(r, Style::fg(P::BORDER));
    let (sym, st) = state_style(g.state());
    f.text(r.x + 1, r.y + 1, 2, sym, st);
    // 縦書き：1行に1文字。
    for (y, c) in (r.y + 3..r.y + r.h - 1).zip(g.title.chars()) {
        f.text(r.x + 1, y, 2, &c.to_string(), Style::fg(P::TEXT));
    }
}

fn open_lane(f: &mut Frame, g: &Graph, r: Rect, active: bool, selected: Option<usize>, now_ms: u64) {
    f.border(
        r,
        if active {
            Style::fg(P::SELECT).bold()
        } else {
            Style::fg(P::BORDER)
        },
    );
    let inner = r.inner();
    let (sym, st) = state_style(g.state());
    let state = if g.ended { "終了" } else { state_text(g.state()) };
    let mut x = inner.x + 1;
    x += f.text(x, inner.y, 2, sym, st) + 1;
    let elapsed = if g.started_ms > 0 {
        clock(now_ms.saturating_sub(g.started_ms))
    } else {
        String::new()
    };
    let title_w = inner.w.saturating_sub(4 + str_width(&elapsed));
    f.text(
        x,
        inner.y,
        title_w,
        &truncate(&g.title, title_w),
        Style::fg(P::TEXT).bold(),
    );
    f.text(
        inner.x + inner.w - 1 - str_width(&elapsed),
        inner.y,
        8,
        &elapsed,
        Style::fg(P::MUTED),
    );
    let mut sub = format!("{} · {state}", g.subtitle);
    if !g.warnings.is_empty() {
        sub = format!("⚠ {} · {sub}", g.warnings.len());
    }
    let sub_style = if g.warnings.is_empty() {
        Style::fg(P::MUTED)
    } else {
        Style::fg(P::NG)
    };
    f.text(
        inner.x + 1,
        inner.y + 1,
        inner.w - 2,
        &truncate(&sub, inner.w - 2),
        sub_style,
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

fn block_height(b: &Block) -> usize {
    match b {
        Block::One(_) => NODE_H,
        // 上下の枠、戻り線の行、メンバーの箱とその間のつなぎ線。
        Block::Loop(m) => 3 + m.len() * NODE_H + m.len().saturating_sub(1),
    }
}

fn block_running(g: &Graph, b: &Block) -> bool {
    match b {
        Block::One(i) => g.nodes[*i].state() == State::Running,
        Block::Loop(m) => m.iter().any(|&i| g.nodes[i].state() == State::Running),
    }
}

fn graph(f: &mut Frame, g: &Graph, r: Rect, selected: Option<usize>, now_ms: u64) {
    let rows = layout(g);
    if rows.is_empty() {
        return;
    }
    let heights: Vec<usize> = rows
        .iter()
        .map(|row| row.iter().map(block_height).max().unwrap_or(NODE_H))
        .collect();
    // 選択中のノード（なければ最後の段）が見えるように、上から何段とばすか決める。
    let contains = |b: &Block, s: usize| match b {
        Block::One(i) => *i == s,
        Block::Loop(m) => m.contains(&s),
    };
    let focus_row = selected
        .and_then(|s| rows.iter().position(|row| row.iter().any(|b| contains(b, s))))
        .unwrap_or(rows.len() - 1);
    let mut first = 0;
    while first < focus_row && heights[first..=focus_row].iter().sum::<usize>() + (focus_row - first) > r.h {
        first += 1;
    }
    let mut y = r.y;
    if first > 0 {
        f.text(r.x, y, r.w, &format!("↑ ほか {first} 段"), Style::fg(P::MUTED));
        y += 1;
    }
    for (ri, row) in rows.iter().enumerate().skip(first) {
        let h = heights[ri];
        if y + h > r.y + r.h {
            f.text(
                r.x,
                (r.y + r.h).saturating_sub(1),
                r.w,
                &format!("↓ ほか {} 段", rows.len() - ri),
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
        for (k, b) in row.iter().take(shown).enumerate() {
            let rect = Rect {
                x: r.x + k * (bw + GAP),
                y,
                w: bw,
                h: block_height(b),
            };
            match b {
                Block::One(i) => node(f, &g.nodes[*i], rect, selected == Some(*i), now_ms),
                Block::Loop(m) => loop_block(f, g, m, rect, selected, now_ms),
            }
        }
        if shown < row.len() {
            let bx = r.x + shown * (bw + GAP);
            f.text(
                bx + 1,
                y + h / 2,
                MORE_W,
                &format!("+{}", row.len() - shown),
                Style::fg(P::MUTED),
            );
        }
        y += h;
        // 次の段へのつなぎ線。次の段が動いていれば色を付けて点滅させる。
        if let Some(next) = rows.get(ri + 1) {
            if y < r.y + r.h {
                let live = next.iter().any(|b| block_running(g, b));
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

/// 周回の履歴のチップ（R1✕ R2✓ …）。入りきらなければ古いものを省く。
fn history(f: &mut Frame, x: usize, y: usize, w: usize, n: &Node) -> usize {
    let chips: Vec<(String, Style)> = n
        .visits
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let (sym, st) = state_style(v.state);
            (format!("R{}{sym} ", i + 1), st)
        })
        .collect();
    let mut start = 0;
    while start < chips.len()
        && chips[start..].iter().map(|(s, _)| str_width(s)).sum::<usize>() + if start > 0 { 2 } else { 0 } > w
    {
        start += 1;
    }
    let mut cx = x;
    if start > 0 {
        cx += f.text(cx, y, 2, "… ", Style::fg(P::MUTED));
    }
    for (s, st) in &chips[start..] {
        cx += f.text(cx, y, (x + w).saturating_sub(cx), s, *st);
    }
    cx - x
}

fn loop_block(f: &mut Frame, g: &Graph, members: &[usize], r: Rect, selected: Option<usize>, now_ms: u64) {
    let running = members.iter().any(|&i| g.nodes[i].state() == State::Running);
    let frame_style = if running {
        Style::fg(P::RUN)
    } else {
        Style::fg(P::MUTED)
    };
    f.border(r, frame_style);
    // 見出しは上の枠線に重ねる：「 ↻ ×4  R1✕ R2✓ … 」
    let count = loop_count(g, members);
    let head = if count > 0 {
        format!(" ↻ ループ ×{count} ")
    } else {
        " ↻ ループ ".to_owned()
    };
    let mut x = r.x + 2;
    x += f.text(x, r.y, r.w.saturating_sub(4), &head, frame_style.bold());
    if count > 1 {
        let busiest = members
            .iter()
            .copied()
            .max_by_key(|&i| g.nodes[i].visits.len())
            .expect("non-empty");
        let room = (r.x + r.w).saturating_sub(x + 3);
        let used = history(f, x, r.y, room, &g.nodes[busiest]);
        f.text(x + used, r.y, 1, " ", frame_style);
    }
    let inner_w = r.w.saturating_sub(4);
    let mut y = r.y + 1;
    for (k, &m) in members.iter().enumerate() {
        node(
            f,
            &g.nodes[m],
            Rect {
                x: r.x + 2,
                y,
                w: inner_w,
                h: NODE_H,
            },
            selected == Some(m),
            now_ms,
        );
        y += NODE_H;
        if k + 1 < members.len() {
            let live = g.nodes[members[k + 1]].state() == State::Running;
            let st = if live {
                Style::fg(P::RUN).pulse()
            } else {
                Style::fg(P::BORDER)
            };
            f.text(r.x + r.w / 2, y, 1, "│", st);
            y += 1;
        }
    }
    let back: Vec<String> = back_edges(g, members)
        .iter()
        .map(|&(a, b)| format!("{} → {}", g.nodes[a].title, g.nodes[b].title))
        .collect();
    let line = if back.is_empty() {
        "↺ 先頭へ戻る".to_owned()
    } else {
        format!("↺ 戻る: {}", back.join(", "))
    };
    f.text(r.x + 2, y, inner_w, &truncate(&line, inner_w), frame_style);
}

fn node(f: &mut Frame, n: &Node, r: Rect, selected: bool, now_ms: u64) {
    let state = n.state();
    let border = if selected {
        Style::fg(P::SELECT).bold()
    } else {
        match state {
            State::Running => Style::fg(P::RUN).pulse(),
            State::Failed => Style::fg(P::NG),
            State::Done | State::Idle => Style::fg(P::BORDER),
        }
    };
    f.border(r, border);
    let x = r.x + 2;
    let w = r.w.saturating_sub(4);
    let y = r.y + 1;

    // 1行目：名前（注意があれば ⚠）とモデル
    let (model, mcolor) = n.model.as_deref().map(model_badge).unwrap_or((String::new(), P::MUTED));
    let mw = if !model.is_empty() && str_width(&model) + 1 + 6 <= w {
        str_width(&model)
    } else {
        0
    };
    let mut name_x = x;
    let name_w = if mw > 0 { w - mw - 1 } else { w };
    if !n.notes.is_empty() {
        name_x += f.text(x, y, 2, "⚠ ", Style::fg(P::NG));
    }
    let title_w = name_w.saturating_sub(name_x - x);
    f.text(
        name_x,
        y,
        title_w,
        &truncate(&n.title, title_w),
        Style::fg(P::TEXT).bold(),
    );
    if mw > 0 {
        f.text(x + w - mw, y, mw, &model, Style::fg(mcolor));
    }
    // 2行目：役割
    f.text(
        x,
        y + 1,
        w,
        &truncate(&n.role.label(), w),
        Style::fg(role_color(&n.role)),
    );
    // 3行目：やること
    let does = if n.does.is_empty() { "—" } else { &n.does };
    f.text(x, y + 2, w, &truncate(does, w), Style::fg(P::MUTED));
    // 4行目：状態と経過時間、周回数
    let (sym, st) = state_style(state);
    let line = match n.current() {
        None => format!("{sym} {}", state_text(state)),
        Some(_) if n.is_main() && state == State::Done => format!("{sym} 待機中"),
        Some(v) => format!(
            "{sym} {} {}",
            state_text(state),
            clock(v.ended_ms.unwrap_or(now_ms).saturating_sub(v.started_ms))
        ),
    };
    let st = if n.is_main() && state == State::Done {
        Style::fg(P::MUTED)
    } else {
        st
    };
    f.text(x, y + 3, w, &line, st);
    if n.visits.len() > 1 {
        let rounds = format!("↻×{}", n.visits.len());
        let rw = str_width(&rounds);
        if str_width(&line) + 1 + rw <= w {
            f.text(x + w - rw, y + 3, rw, &rounds, Style::fg(P::RUN).bold());
        }
    }
    // 5行目：この周回で実行したツール。なければ次の手順か補足。
    let tools = n.current().map(|v| v.tools.as_slice()).unwrap_or(&[]);
    if !tools.is_empty() {
        let mut chips: Vec<(String, Style)> = Vec::new();
        let mut used = 0;
        for t in tools.iter().rev() {
            let (sym, st) = state_style(t.state);
            let chip = format!("{sym}{} ", t.name);
            let cw = str_width(&chip);
            if used + cw > w {
                break;
            }
            used += cw;
            chips.push((chip, st));
        }
        let mut cx = x;
        for (chip, st) in chips.iter().rev() {
            cx += f.text(cx, y + 4, (x + w).saturating_sub(cx), chip, *st);
        }
    } else if !n.next.is_empty() {
        let next: Vec<&str> = n
            .next
            .iter()
            .map(|s| if s == crate::defs::DONE { "完了" } else { s.as_str() })
            .collect();
        f.text(
            x,
            y + 4,
            w,
            &truncate(&format!("次 → {}", next.join(", ")), w),
            Style::fg(P::MUTED),
        );
    } else if !n.info.is_empty() {
        f.text(x, y + 4, w, &truncate(&n.info, w), Style::fg(P::MUTED));
    } else if n.current().is_some() {
        f.text(x, y + 4, w, "ツール実行なし", Style::fg(P::DIM));
    }
}

fn role_color(role: &Role) -> Rgb {
    match role {
        Role::Main => P::OPUS,
        Role::Agent(_) => P::SONNET,
        Role::Harness(_) => P::OK,
        Role::Human => P::FABLE,
        Role::Other(_) => P::MUTED,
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
    let (sym, st) = state_style(n.state());
    let mut cx = x + f.text(x, r.y + 1, w, "選択中 ", Style::fg(P::MUTED));
    cx += f.text(cx, r.y + 1, w, &n.title, Style::fg(P::TEXT).bold()) + 1;
    if let Some(m) = &n.model {
        let (label, color) = model_badge(m);
        cx += f.text(cx, r.y + 1, w, &label, Style::fg(color)) + 1;
    }
    cx += f.text(cx, r.y + 1, w, sym, st) + 1;
    let tools = n.current().map_or(0, |v| v.tools.len());
    let failed = n
        .current()
        .map_or(0, |v| v.tools.iter().filter(|t| t.state == State::Failed).count());
    let rounds = if n.visits.len() > 1 {
        format!(" · {} 周目", n.visits.len())
    } else {
        String::new()
    };
    let elapsed = n
        .current()
        .map(|v| clock(v.ended_ms.unwrap_or(now_ms).saturating_sub(v.started_ms)))
        .unwrap_or_default();
    let state = if n.is_main() && n.state() == State::Done {
        "待機中"
    } else {
        state_text(n.state())
    };
    let detail = if n.current().is_some() {
        format!("{state}{rounds} · ツール {tools} 回（NG {failed}）· {elapsed}")
    } else {
        format!("{state} · {}", n.role.label())
    };
    f.text(cx, r.y + 1, (x + w).saturating_sub(cx), &detail, Style::fg(P::MUTED));
    // 注意書き、周回の履歴、または送った文
    if n.notes.is_empty() && n.visits.len() > 1 {
        let used = f.text(x, r.y + 2, w, "周回 ", Style::fg(P::MUTED));
        history(f, x + used, r.y + 2, w.saturating_sub(used), n);
    }
    let (line, style) = if let Some(note) = n.notes.first() {
        (format!("⚠ {note}"), Style::fg(P::NG))
    } else {
        match app.sent.get(&g.id).and_then(|v| v.last()) {
            Some(t) => (format!("送信済み → {t}"), Style::fg(P::MUTED)),
            None => (format!("{} への送信はまだありません", g.title), Style::fg(P::MUTED)),
        }
    };
    if !(n.notes.is_empty() && n.visits.len() > 1) {
        f.text(x, r.y + 2, w, &truncate(&line, w), style);
    }
    // 入力欄
    match &app.mode {
        Mode::Input(buf) => {
            let mut cx = x + f.text(x, r.y + 3, 2, "› ", Style::fg(P::SELECT).bold());
            let hint = "Enter 送信 · Esc 取消";
            let room = w.saturating_sub(str_width(hint) + 4);
            cx += f.text(cx, r.y + 3, room, &tail(buf, room), Style::fg(P::TEXT));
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
        assert_eq!(lane_widths(3, 1, &[false; 3], 140), [34, 70, 34]);
        assert_eq!(lane_widths(3, 0, &[false; 3], 100), [60, 34, 4]);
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
        let text = render(&app, now, 140, 50).to_plain();
        for needle in [
            "cockpit",
            "セッション 2",
            "↻×4",
            "R4◐",
            "並列 ×2",
            "選択中",
            "✕Bash",
            "Sonnet 5.5",
            "サブエージェント",
        ] {
            assert!(text.contains(needle), "missing {needle:?} in:\n{text}");
        }
    }

    #[test]
    fn renders_a_loop_frame_with_its_return_edge() {
        let (app, now) = fixtures::sample_loop_app();
        let text = render(&app, now, 120, 50).to_plain();
        for needle in ["↻ ループ ×3", "↺ 戻る: review → implement", "implement", "review"] {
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
        let text = render(&app, now, 140, 50).to_plain();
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
