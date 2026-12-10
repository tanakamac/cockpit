// SPDX-License-Identifier: AGPL-3.0-only

//! cockpit の入口。
//!
//! - `cockpit [--socket <パス>]`：セッションを待ち受けて、画面に縦のフロー図を描く
//! - `cockpit --headless`：画面を使わない。届いたイベントを1行ずつ出し、標準入力の各行を
//!   直近に動いたセッションへ送る（スクリプトやテスト用）
//! - `cockpit preview <出力先>`：見本の画面を SVG に書き出す（PR やドキュメント用）

use cockpit::app::{Action, App};
use cockpit::hub::{Hub, now_ms};
use cockpit::live::build;
use cockpit::server::{OnEnvelope, Server};
use cockpit::{ansi, fixtures, render, svg, term};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

enum Msg {
    Input(Vec<u8>),
    Changed,
    InputClosed,
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("preview") {
        let dir = args.get(2).map(String::as_str).unwrap_or("preview");
        if let Err(e) = preview(Path::new(dir)) {
            eprintln!("cockpit preview: {e}");
            std::process::exit(1);
        }
        return;
    }
    let path = cockpit::socket_path(&args, std::env::var("COCKPIT_SOCKET").ok());
    let result = if args.iter().any(|a| a == "--headless") {
        headless(&path)
    } else {
        run(&path)
    };
    if let Err(e) = result {
        eprintln!("cockpit: {e}");
        std::process::exit(1);
    }
}

fn preview(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let shots = [
        ("sessions.svg", fixtures::sample_app(), 140, 50),
        ("typing.svg", fixtures::sample_app_typing(), 140, 50),
        ("loop.svg", fixtures::sample_loop_app(), 120, 50),
        ("empty.svg", (App::new("/tmp/cockpit.sock"), 0), 100, 24),
    ];
    for (name, (app, now), w, h) in shots {
        let path = dir.join(name);
        std::fs::write(&path, svg::to_svg(&render::render(&app, now, w, h)))?;
        println!("{}", path.display());
    }
    Ok(())
}

fn headless(path: &Path) -> io::Result<()> {
    let hub = Hub::new();
    let on_envelope: OnEnvelope = Arc::new(|env| {
        println!("[{}] {}", cockpit::event::short(&env.session_id), env.event.describe());
    });
    let server = Server::start(path, hub.clone(), on_envelope)?;
    println!("cockpit: {} で待ち受け中", server.path().display());
    for line in io::stdin().lines() {
        let line = line?;
        let text = line.trim();
        if text.is_empty() {
            continue;
        }
        match hub.sessions().last() {
            Some(s) if hub.send(&s.id, text) => println!("→ {} へ送信", cockpit::event::short(&s.id)),
            _ => println!("送信先のセッションがありません"),
        }
    }
    Ok(())
}

fn run(path: &Path) -> io::Result<()> {
    let hub = Hub::new();
    let (tx, rx) = mpsc::channel::<Msg>();
    let changed = tx.clone();
    let on_envelope: OnEnvelope = Arc::new(move |_| {
        let _ = changed.send(Msg::Changed);
    });
    let server = Server::start(path, hub.clone(), on_envelope)?;

    // キー入力は別スレッドで読み、メインのループに渡す。
    let input = tx.clone();
    thread::spawn(move || {
        let mut stdin = io::stdin();
        let mut buf = [0u8; 256];
        loop {
            match stdin.read(&mut buf) {
                Ok(0) | Err(_) => {
                    let _ = input.send(Msg::InputClosed);
                    return;
                }
                Ok(n) => {
                    if input.send(Msg::Input(buf[..n].to_vec())).is_err() {
                        return;
                    }
                }
            }
        }
    });

    let screen = term::Screen::enter()?;
    // パニックしても端末を元に戻す。
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = io::stdout().write_all(b"\x1b[0m\x1b[?25h\x1b[?1049l");
        let _ = std::process::Command::new("stty").arg("sane").status();
        default_hook(info);
    }));

    let mut app = App::new(&server.path().display().to_string());
    let mut pending: Vec<u8> = Vec::new();
    let mut out = io::stdout();
    let mut last_size = (0, 0);
    loop {
        let graphs = hub
            .sessions()
            .into_iter()
            .map(|s| build(&s.id, &s.cwd, &hub.events(&s.id)))
            .collect();
        app.set_graphs(graphs);
        let size = term::size();
        if size != last_size {
            out.write_all(b"\x1b[2J")?;
            last_size = size;
        }
        let frame = render::render(&app, now_ms(), size.0, size.1);
        out.write_all(ansi::to_ansi(&frame).as_bytes())?;
        out.flush()?;

        // 実行中の経過時間のため、何もなくても0.5秒ごとに描き直す。
        match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(Msg::Input(bytes)) => {
                pending.extend(bytes);
                let (keys, used) = term::parse_keys(&pending);
                pending.drain(..used);
                for key in keys {
                    match app.handle(key) {
                        Action::Quit => {
                            drop(screen);
                            return Ok(());
                        }
                        Action::Send { session, text } => {
                            if !hub.send(&session, &text) {
                                app.notice = Some("送信できませんでした（セッションが見つかりません）".into());
                            }
                        }
                        Action::None => {}
                    }
                }
            }
            Ok(Msg::Changed) | Err(mpsc::RecvTimeoutError::Timeout) => {}
            Ok(Msg::InputClosed) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    drop(screen);
    Ok(())
}
