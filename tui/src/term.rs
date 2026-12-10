// SPDX-License-Identifier: AGPL-3.0-only

//! 端末の制御。外部 crate を使わず、raw モードの切り替えと画面サイズの取得は `stty` に任せる
//! （macOS / Linux 前提）。

use crate::app::Key;
use std::io::{self, Write};
use std::process::{Command, Stdio};

fn stty(args: &[&str]) -> io::Result<String> {
    let out = Command::new("stty")
        .args(args)
        .stdin(Stdio::inherit())
        .stderr(Stdio::null())
        .output()?;
    if !out.status.success() {
        return Err(io::Error::other("stty failed"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// (列数, 行数)。取れなければ 80×24。
pub fn size() -> (usize, usize) {
    stty(&["size"])
        .ok()
        .and_then(|s| {
            let mut it = s.split_whitespace().map(|n| n.parse::<usize>().ok());
            let rows = it.next()??;
            let cols = it.next()??;
            Some((cols, rows))
        })
        .filter(|&(c, r)| c > 0 && r > 0)
        .unwrap_or((80, 24))
}

/// raw モードと代替画面に入り、drop で元に戻す。
pub struct Screen {
    saved: String,
}

impl Screen {
    pub fn enter() -> io::Result<Screen> {
        let saved = stty(&["-g"])?.trim().to_owned();
        stty(&["raw", "-echo"])?;
        let mut out = io::stdout();
        // 代替画面、カーソル非表示、画面消去。
        out.write_all(b"\x1b[?1049h\x1b[?25l\x1b[2J")?;
        out.flush()?;
        Ok(Screen { saved })
    }

    pub fn restore(&self) {
        let mut out = io::stdout();
        let _ = out.write_all(b"\x1b[0m\x1b[?25h\x1b[?1049l");
        let _ = out.flush();
        let _ = stty(&[&self.saved]);
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        self.restore();
    }
}

/// 端末から届いたバイト列をキーに分ける。途中で切れたマルチバイトや ESC 列は、
/// 返り値の2つ目（使い切ったバイト数）を見て次回に回す。
pub fn parse_keys(buf: &[u8]) -> (Vec<Key>, usize) {
    let mut keys = Vec::new();
    let mut i = 0;
    while i < buf.len() {
        let b = buf[i];
        match b {
            0x1b => {
                if i + 1 >= buf.len() {
                    // ESC だけで止まっている：単独の Esc とみなす（矢印キーは1回の read でまとめて届く）。
                    keys.push(Key::Esc);
                    i += 1;
                } else if buf[i + 1] == b'[' || buf[i + 1] == b'O' {
                    let Some(&code) = buf.get(i + 2) else { break };
                    // CSI の終端まで読む（例: ESC [ 1 ; 5 C）。
                    let mut j = i + 2;
                    while j < buf.len() && !(0x40..=0x7e).contains(&buf[j]) {
                        j += 1;
                    }
                    if j >= buf.len() {
                        break;
                    }
                    let fin = if code.is_ascii_digit() { buf[j] } else { code };
                    match fin {
                        b'A' => keys.push(Key::Up),
                        b'B' => keys.push(Key::Down),
                        b'C' => keys.push(Key::Right),
                        b'D' => keys.push(Key::Left),
                        _ => {}
                    }
                    i = j + 1;
                } else {
                    keys.push(Key::Esc);
                    i += 1;
                }
            }
            b'\r' | b'\n' => {
                keys.push(Key::Enter);
                i += 1;
            }
            0x7f | 0x08 => {
                keys.push(Key::Backspace);
                i += 1;
            }
            0x03 => {
                keys.push(Key::CtrlC);
                i += 1;
            }
            b'\t' => {
                keys.push(Key::Tab);
                i += 1;
            }
            b if b < 0x20 => i += 1,
            _ => {
                let len = match b {
                    0x00..=0x7f => 1,
                    0xc0..=0xdf => 2,
                    0xe0..=0xef => 3,
                    0xf0..=0xf7 => 4,
                    _ => {
                        i += 1;
                        continue;
                    }
                };
                if i + len > buf.len() {
                    break;
                }
                if let Ok(s) = std::str::from_utf8(&buf[i..i + len]) {
                    keys.extend(s.chars().map(Key::Char));
                }
                i += len;
            }
        }
    }
    (keys, i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_arrows_enter_and_text() {
        let (keys, used) = parse_keys(b"\x1b[A\x1b[B\x1bOC\x1b[1;5Da\r\x7f");
        assert_eq!(
            keys,
            [
                Key::Up,
                Key::Down,
                Key::Right,
                Key::Left,
                Key::Char('a'),
                Key::Enter,
                Key::Backspace
            ]
        );
        assert_eq!(used, 18);
    }

    #[test]
    fn parses_utf8_and_keeps_partial_sequences() {
        let bytes = "あい".as_bytes();
        let (keys, used) = parse_keys(&bytes[..4]);
        assert_eq!((keys, used), (vec![Key::Char('あ')], 3));
        let (keys, used) = parse_keys(b"x\x1b[");
        assert_eq!((keys, used), (vec![Key::Char('x')], 1));
    }

    #[test]
    fn lone_escape_and_ctrl_c() {
        assert_eq!(parse_keys(b"\x1b").0, [Key::Esc]);
        assert_eq!(parse_keys(b"\x03").0, [Key::CtrlC]);
        assert_eq!(parse_keys(b"\t").0, [Key::Tab]);
        assert_eq!(parse_keys(b"\x1bx").0, [Key::Esc, Key::Char('x')]);
    }
}
