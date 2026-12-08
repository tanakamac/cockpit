// SPDX-License-Identifier: AGPL-3.0-only

//! フレームを端末向けのエスケープシーケンスにする（24ビットカラー）。

use crate::frame::{Cell, Frame, Style};
use std::fmt::Write;

fn sgr(out: &mut String, st: Style) {
    let _ = write!(
        out,
        "\x1b[0;38;2;{};{};{};48;2;{};{};{}",
        st.fg.0, st.fg.1, st.fg.2, st.bg.0, st.bg.1, st.bg.2
    );
    if st.bold {
        out.push_str(";1");
    }
    if st.pulse {
        // 明滅は端末によって無視されるが、色だけでも実行中だと分かる。
        out.push_str(";5");
    }
    out.push('m');
}

/// 画面全体を描き直す文字列。行ごとにカーソルを置くので、全角の幅の解釈違いが次の行へ波及しない。
pub fn to_ansi(f: &Frame) -> String {
    let mut out = String::with_capacity(f.width * f.height * 4);
    let mut cur: Option<Style> = None;
    for (y, row) in f.rows().enumerate() {
        let _ = write!(out, "\x1b[{};1H", y + 1);
        for cell in row {
            let Cell::Char(c, st) = *cell else { continue };
            if cur != Some(st) {
                sgr(&mut out, st);
                cur = Some(st);
            }
            out.push(c);
        }
    }
    out.push_str("\x1b[0m");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{Style, palette};

    #[test]
    fn emits_positions_colours_and_text_once_per_style_change() {
        let mut f = Frame::new(4, 2);
        f.text(0, 0, 4, "日x", Style::fg(palette::OK).bold());
        let s = to_ansi(&f);
        assert!(s.starts_with("\x1b[1;1H\x1b[0;38;2;86;211;100;48;2;13;17;23;1m日x"));
        assert!(s.contains("\x1b[2;1H"));
        assert!(s.ends_with("\x1b[0m"));
        // 全角の右半分は出力しない。
        assert_eq!(s.matches('日').count(), 1);
    }
}
