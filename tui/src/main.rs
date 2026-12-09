// SPDX-License-Identifier: AGPL-3.0-only

//! いまは疎通確認用の行ベース UI。届いたイベントを1行ずつ表示し、入力した行を選択中のセッションへ送る。

use cockpit::event::short;
use cockpit::hub::Hub;
use cockpit::server::{OnEnvelope, Server};
use std::io::{self, BufRead, Write};
use std::path::Path;
use std::sync::Arc;

const HELP: &str = "\
コマンド:
  /ls          セッション一覧
  /use <番号>   送信先のセッションを選ぶ
  /help        このヘルプ
  /quit        終了
それ以外の行は、選択中のセッションへメッセージとして送ります。";

fn label(id: &str, cwd: &str) -> String {
    let dir = Path::new(cwd).file_name().and_then(|n| n.to_str()).unwrap_or("");
    if dir.is_empty() {
        short(id).to_owned()
    } else {
        format!("{dir}:{}", short(id))
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = cockpit::socket_path(&args, std::env::var("COCKPIT_SOCKET").ok());
    let hub = Hub::new();
    let on_envelope: OnEnvelope = Arc::new(|env| {
        println!("[{}] {}", label(&env.session_id, &env.cwd), env.event.describe());
    });
    let server = match Server::start(&path, hub.clone(), on_envelope) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("cockpit: ソケットを開けません: {e}");
            std::process::exit(1);
        }
    };
    println!(
        "cockpit: {} で待ち受け中。/help でコマンド一覧。",
        server.path().display()
    );

    let mut selected: Option<String> = None;
    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let sessions = hub.sessions();
        match line.split_once(' ').map_or((line, ""), |(a, b)| (a, b.trim())) {
            ("/quit", _) => break,
            ("/help", _) => println!("{HELP}"),
            ("/ls", _) => {
                if sessions.is_empty() {
                    println!("（まだセッションがありません）");
                }
                for (i, s) in sessions.iter().enumerate() {
                    let mark = if selected.as_deref() == Some(s.id.as_str()) {
                        "*"
                    } else {
                        " "
                    };
                    let state = if s.ended { "終了" } else { "接続中" };
                    println!(
                        "{mark}{}: {}  {state}  イベント{}件",
                        i + 1,
                        label(&s.id, &s.cwd),
                        s.event_count
                    );
                }
            }
            ("/use", n) => match n.parse::<usize>().ok().and_then(|n| sessions.get(n.wrapping_sub(1))) {
                Some(s) => {
                    selected = Some(s.id.clone());
                    println!("送信先: {}", label(&s.id, &s.cwd));
                }
                None => println!("番号が正しくありません。/ls で確認してください。"),
            },
            _ if line.starts_with('/') => println!("知らないコマンドです。/help を見てください。"),
            _ => {
                // 1つしかなければ自動で選ぶ。
                if selected.is_none() && sessions.len() == 1 {
                    selected = Some(sessions[0].id.clone());
                }
                match &selected {
                    Some(id) if hub.send(id, line) => println!("→ 送信しました（次の受信で届きます）"),
                    _ => println!("送信先がありません。/ls と /use で選んでください。"),
                }
            }
        }
        let _ = io::stdout().flush();
    }
    drop(server);
}
