# cockpit

AIエージェント同士の連携を、グラフとして可視化するダッシュボード。

> 開発初期段階です。いまは Claude Code のセッションと cockpit の間でやり取りできることを確かめる段階です。

## しくみ

- **cockpit**（`tui/`）：ターミナルで動く Rust のアプリ。複数のセッションを横に並べ、それぞれの作業を縦のフロー図で描きます。外部 crate に依存しません。
- **cockpit-bridge**（`mod/cockpit-bridge/`）：Claude Code の mod。セッションで起きたこと（サブエージェントの起動、ツールの実行、ターンの終了）を cockpit に送り、cockpit で打ったメッセージをそのセッションのプロンプトとして送り込みます。

両者は Unix ソケット（既定 `/tmp/cockpit.sock`）でつながります。

## 手元で試す

必要なもの：Rust、mod が使える Claude Code（v2.1.287 以降）。macOS か Linux。

1. cockpit を起動する

   ```sh
   cargo run --manifest-path tui/Cargo.toml
   ```

   `cockpit: /tmp/cockpit.sock で待ち受け中` と出れば準備完了です。

2. 別のターミナルで、mod を読み込んで Claude Code を起動する（作業したいプロジェクトのフォルダで）

   ```sh
   claude --plugin-dir /path/to/cockpit/mod/cockpit-bridge
   ```

   読み込まれたかは、Claude Code で `/plugin` を開くと `1 mod active · cockpit-bridge` のように表示されます。

3. Claude Code でサブエージェントを使う作業を頼むと、cockpit にイベントが1行ずつ流れます。

4. 操作はキーボードだけです。

   | キー | 動作 |
   |---|---|
   | `←` `→` | セッションを切り替える |
   | `↑` `↓` | ノードを選ぶ |
   | `Enter` | 選択中のセッションへ送る文を入力する（もう一度 `Enter` で送信、`Esc` で取り消し） |
   | `c` | 他のセッションをまとめて縮める／戻す |
   | `q` | 終了 |

   送った文は、そのセッションのプロンプトとして届きます。

うまくいかないとき：

- 組織のアカウント（Team / Enterprise）では、管理者の設定で mod が読み込まれないことがあります。
- ソケットの場所を変えるときは、cockpit を `--socket <パス>` で起動し、mod の `socketPath` 設定を同じ値にします。

## 開発

このリポジトリは [Claude Code](https://code.claude.com) での開発を前提にしています。
プロジェクトの方針とコマンドは [CLAUDE.md](./CLAUDE.md) にあります。

## ライセンス

[GNU Affero General Public License v3.0](./LICENSE)
