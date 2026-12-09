// SPDX-License-Identifier: AGPL-3.0-only

//! cockpit の入口。
//!
//! - `cockpit`：実行中のセッションを待ち受けて描く（LIVE）。Tab で定義の表示（SIM）に切り替え
//! - `cockpit sim`：定義の表示（SIM）から始める
//! - `cockpit --headless`：画面を使わない。届いたイベントを1行ずつ出し、標準入力の各行を
//!   直近に動いたセッションへ送る（スクリプトやテスト用）
//! - `cockpit preview <出力先>`：見本の画面を SVG に書き出す（PR やドキュメント用）。
//!   `--claude <フォルダ>` を付けると、そのフォルダの定義を SIM で描いて書き出す
//!
//! 共通のオプション：`--socket <パス>`、`--claude <.claude フォルダ>`（何度でも。省略時は
//! 作業フォルダの `.claude` と `~/.claude`）

use cockpit::app::{Action, App, View};
use cockpit::hub::{Hub, now_ms};
use cockpit::live::build;
use cockpit::server::{OnEnvelope, Server};
use cockpit::{ansi, defs, fixtures, graph, render, svg, term};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

enum Msg {
    Input(Vec<u8>),
    Changed,
    InputClosed,
}

/// 定義を読み直す間隔。保存した変更がこの間隔で画面に出る。
const RELOAD_EVERY: Duration = Duration::from_secs(2);

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).filter(|p| p.is_absolute())
}

/// `--claude` で渡された根。なければ既定（作業フォルダと ~/.claude）。
fn roots(args: &[String]) -> Vec<PathBuf> {
    let given: Vec<PathBuf> = args
        .windows(2)
        .filter(|w| w[0] == "--claude")
        .map(|w| PathBuf::from(&w[1]))
        .collect();
    if !given.is_empty() {
        return given;
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    defs::default_roots(&cwd, home().as_deref())
}

fn load_definitions(roots: &[PathBuf]) -> Vec<graph::Graph> {
    graph::definitions(&defs::load(roots), home().as_deref())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let result = match args.get(1).map(String::as_str) {
        Some("preview") => {
            let dir = args
                .get(2)
                .filter(|a| !a.starts_with("--"))
                .map(String::as_str)
                .unwrap_or("preview");
            let defs_roots = args.iter().any(|a| a == "--claude").then(|| roots(&args));
            preview(Path::new(dir), defs_roots.as_deref())
        }
        Some("sim") => run(&args, View::Sim),
        _ if args.iter().any(|a| a == "--headless") => {
            headless(&cockpit::socket_path(&args, std::env::var("COCKPIT_SOCKET").ok()))
        }
        _ => run(&args, View::Live),
    };
    if let Err(e) = result {
        eprintln!("cockpit: {e}");
        std::process::exit(1);
    }
}

fn write_svg(dir: &Path, name: &str, app: &App, now: u64, w: usize, h: usize) -> io::Result<()> {
    let path = dir.join(name);
    std::fs::write(&path, svg::to_svg(&render::render(app, now, w, h)))?;
    println!("{}", path.display());
    Ok(())
}

fn preview(dir: &Path, claude: Option<&[PathBuf]>) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    if let Some(roots) = claude {
        // 実際の定義を SIM で、レーンごとに1枚ずつ。
        let lanes = load_definitions(roots);
        if lanes.is_empty() {
            return Err(io::Error::other("定義が見つかりません"));
        }
        let mut app = App::new("");
        app.view = View::Sim;
        app.set_definitions(lanes);
        write_svg(dir, "sim-overview.svg", &app, 0, 160, 56)?;
        for i in 0..app.sim.graphs.len() {
            let id = app.active_graph().map(|g| g.id.clone()).unwrap_or_default();
            let name = format!(
                "sim-{:02}-{}.svg",
                i + 1,
                id.replace(|c: char| !c.is_ascii_alphanumeric() && c != '-', "_")
            );
            write_svg(dir, &name, &app, 0, 160, 56)?;
            app.handle(cockpit::app::Key::Right);
        }
        return Ok(());
    }
    let shots = [
        ("sessions.svg", fixtures::sample_app(), 140, 52),
        ("typing.svg", fixtures::sample_app_typing(), 140, 52),
        ("loop.svg", fixtures::sample_loop_app(), 120, 52),
        ("sim.svg", fixtures::sample_sim_app(), 140, 60),
        ("empty.svg", (App::new("/tmp/cockpit.sock"), 0), 100, 24),
    ];
    for (name, (app, now), w, h) in shots {
        write_svg(dir, name, &app, now, w, h)?;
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

fn run(args: &[String], view: View) -> io::Result<()> {
    let path = cockpit::socket_path(args, std::env::var("COCKPIT_SOCKET").ok());
    let roots = roots(args);
    let hub = Hub::new();
    let (tx, rx) = mpsc::channel::<Msg>();
    let changed = tx.clone();
    let on_envelope: OnEnvelope = Arc::new(move |_| {
        let _ = changed.send(Msg::Changed);
    });
    // SIM から始めるときは、ソケットが使えなくても（別の cockpit が動いていても）定義は見られる。
    let server = match Server::start(&path, hub.clone(), on_envelope) {
        Ok(s) => Some(s),
        Err(e) if view == View::Sim => {
            eprintln!("cockpit: LIVE は使えません（{e}）");
            None
        }
        Err(e) => return Err(e),
    };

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

    let socket = server
        .as_ref()
        .map(|s| s.path().display().to_string())
        .unwrap_or_else(|| "（使えません）".into());
    let mut app = App::new(&socket);
    app.view = view;
    let mut pending: Vec<u8> = Vec::new();
    let mut out = io::stdout();
    let mut last_size = (0, 0);
    let mut last_reload: Option<Instant> = None;
    loop {
        if last_reload.is_none_or(|t| t.elapsed() >= RELOAD_EVERY) {
            app.set_definitions(load_definitions(&roots));
            last_reload = Some(Instant::now());
        }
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
