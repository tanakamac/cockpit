// SPDX-License-Identifier: AGPL-3.0-only

//! cockpit：Claude Code のセッションを外から見て、話しかけるための TUI。

pub mod ansi;
pub mod app;
pub mod defs;
pub mod event;
pub mod fixtures;
pub mod frame;
pub mod graph;
pub mod http;
pub mod hub;
pub mod json;
pub mod live;
pub mod render;
pub mod server;
pub mod sim;
pub mod svg;
pub mod term;
pub mod yaml;

use std::path::PathBuf;

/// mod 側の既定値（cockpit-bridge の `socketPath`）と合わせること。
pub const DEFAULT_SOCKET: &str = "/tmp/cockpit.sock";

/// `--socket` 引数、`COCKPIT_SOCKET` 環境変数、既定値の順に決める。
pub fn socket_path(args: &[String], env: Option<String>) -> PathBuf {
    let from_args = args.windows(2).find(|w| w[0] == "--socket").map(|w| w[1].clone());
    PathBuf::from(
        from_args
            .or(env)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_SOCKET.to_owned()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_socket_path() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            socket_path(&args(&["cockpit", "--socket", "/x.sock"]), Some("/env.sock".into())),
            PathBuf::from("/x.sock")
        );
        assert_eq!(
            socket_path(&args(&["cockpit"]), Some("/env.sock".into())),
            PathBuf::from("/env.sock")
        );
        assert_eq!(socket_path(&args(&["cockpit"]), None), PathBuf::from(DEFAULT_SOCKET));
        assert_eq!(
            socket_path(&args(&["cockpit"]), Some(String::new())),
            PathBuf::from(DEFAULT_SOCKET)
        );
    }
}
