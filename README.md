# cockpit

AIエージェント同士の連携を、グラフとして可視化するダッシュボード。

> 開発初期段階です。いまは Claude Code のセッションと cockpit の間でやり取りできることを確かめる段階です。

## しくみ

- **cockpit**（`cmd/cockpit/` と `internal/`）：ターミナルで動く Go のアプリ。複数のセッションを横に並べ、それぞれの作業を縦のフロー図で描きます。Go の標準ライブラリだけで書いていて、外部モジュールに依存しません。
- **cockpit-bridge**（`mod/cockpit-bridge/`）：Claude Code の mod。セッションで起きたこと（サブエージェントの起動、ツールの実行、ターンの終了）を cockpit に送り、cockpit で打ったメッセージをそのセッションのプロンプトとして送り込みます。

両者は Unix ソケット（既定 `/tmp/cockpit.sock`）でつながります。

## インストール

macOS と Linux に対応しています。

### cockpit 本体

Go がなくても入れられます（GitHub Releases のバイナリを使います）：

```sh
curl -fsSL https://raw.githubusercontent.com/tanakamac/cockpit/main/install.sh | sh
```

- `~/.local/bin/cockpit` に入ります。場所は `COCKPIT_INSTALL_DIR`、版は `COCKPIT_VERSION=v0.1.0` のように変えられます。
- ダウンロードしたファイルは Release の `SHA256SUMS` と照合してから入れます。[gh](https://cli.github.com) があれば、このリポジトリの GitHub Actions でビルドされたこと（来歴の証明）も確かめます。
- 手で入れる場合は [Releases](https://github.com/tanakamac/cockpit/releases) から `cockpit_<OS>_<CPU>.tar.gz` を取り、`gh attestation verify <ファイル> --repo tanakamac/cockpit` で確かめられます。

Go があれば：

```sh
go install github.com/tanakamac/cockpit/cmd/cockpit@latest
```

### Claude Code 側（cockpit-bridge）

このリポジトリはプラグインのマーケットプレイスを兼ねています。Claude Code で：

```
/plugin install cockpit-bridge --marketplace tanakamac/cockpit
```

シェルからなら `claude plugin marketplace add tanakamac/cockpit` のあと `claude plugin install cockpit-bridge@cockpit`。

## 手元で試す

ソースから動かす場合。必要なもの：Go、mod が使える Claude Code（v2.1.287 以降）。macOS か Linux。

1. cockpit を起動する

   ```sh
   go run ./cmd/cockpit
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
   | `Tab` | 定義の表示（SIM）に切り替える |
   | `q` | 終了 |

   送った文は、そのセッションのプロンプトとして届きます。

うまくいかないとき：

- 組織のアカウント（Team / Enterprise）では、管理者の設定で mod が読み込まれないことがあります。
- ソケットの場所を変えるときは、cockpit を `--socket <パス>` で起動し、mod の `socketPath` 設定を同じ値にします。

## スキルにプレイブックを書く

スキル（`.claude/skills/<名前>/SKILL.md`）の frontmatter に `cockpit.steps` を書くと、cockpit はそのスキルを手順のグラフ（プレイブック）として読みます。

```yaml
---
name: ship
description: 実装からレビュー、QA まで
cockpit:
  steps:
    - id: implement
      by: agent:implementer      # 担当：main / agent:<名前> / harness:<名前> / human
      does: 小さな単位で実装してコミットする
      next: [check]
    - id: check
      by: harness:test
      does: テストを通す
      next: [review, implement]  # 分岐。NG なら実装に戻る
    - id: review
      by: agent:reviewer
      does: 差分を読み、問題があれば差し戻す
      next: [implement, qa]
    - id: qa
      by: agent:qa
      does: 実際に動かして確かめる
      next: [done]               # done で終わり
---
```

- `by` に名前だけを書いた場合、`.claude/agents/` にその名前のエージェントがいればエージェントとして扱います。
- エージェント定義（`.claude/agents/*.md`）の `model` は、担当の手順に自動で表示されます。手順ごとに `model:` で上書きもできます。
- 読み込むのは、作業フォルダの `.claude/` とホームの `~/.claude/`（同じ名前なら作業フォルダが優先）です。`--claude <フォルダ>` で指定もできます（何度でも）。

## 定義を辿る（SIM）

`cockpit sim`（または起動後に `Tab`）で、スキルとエージェントの定義をグラフで見られます。何も動かしていなくても表示でき、保存した変更は2秒ほどで画面に出ます。
手順のあるスキルでは、手順を1つずつ進めて流れを確かめられます。次に進める先には `[1]` `[2]` の番号が付きます。

| キー | 動作 |
|---|---|
| `Enter` | 1番目の候補へ進む |
| `1`〜`9` | その番号の候補へ進む（分岐や差し戻しを選ぶ） |
| `⌫` | 1手戻る |
| `r` | 最初から |
| `←` `→` | スキルを切り替える |
| `↑` `↓` | 手順を選ぶ |
| `Tab` | 実行中の表示（LIVE）に戻る |

LIVE では、定義上の手順のうちまだ動いていないものは灰色で表示します。

## 開発

このリポジトリは [Claude Code](https://code.claude.com) での開発を前提にしています。
プロジェクトの方針とコマンドは [CLAUDE.md](./CLAUDE.md) にあります。

## ライセンス

[GNU Affero General Public License v3.0](./LICENSE)
