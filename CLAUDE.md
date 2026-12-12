# cockpit — Claude Code 向けプロジェクトガイド

AIエージェント同士の連携（呼び出し・メッセージ・委譲）をグラフとして可視化するダッシュボード。
このリポジトリは最初から Claude Code で開発する前提で構成している。

## ワークフロー

- 複数ファイルにまたがる変更や設計判断を伴う作業は、先に計画を立ててから着手する。
- 変更は検証できる小さな単位に分け、単位ごとに確認してから次へ進む。
- 「直した」と言う前に、実物で動かして確認する。バグは症状を再現してから根本原因を追う。

## 設計の芯

- **データモデルはイベントログ**：エージェントの送信・受信・開始・終了をイベントとして記録し、
  送信 → 受信の因果関係（happens-before）で有向グラフを組み立てる。
- **ビューは同じデータの射影**：
  - 構造ビュー：どのエージェントがどれを呼ぶか（呼び出しグラフ）
  - 時間ビュー：並行実行のタイムライン／シーケンス図
- **入力アダプタは差し替え可能**：最初の入力は Claude Code のセッションログ（サブエージェント委譲を含む）。
  他フレームワーク（LangGraph、OpenTelemetry など）はアダプタを追加して取り込む。正規化後のイベント型は1つに保つ。
- **グラフは1つの形**（`internal/graph`）：実行中のセッションも、スキルの定義（プレイブック）も同じ `Graph` で表す。
  - ノード：手順または役割。「誰が（role）」「何をするか（does）」「モデル」と、動いた記録（visits）を持つ
  - 線：定義上の次（Planned）、起動（Spawn）、時間の前後（Then）、引き継ぎ（Handoff）、返答（Reply）
  - 配置：返答以外の線で強連結成分を求め、互いに行き来できる集まりをループとして畳み、残りを最長経路で段に並べる
- 将来の拡張候補：待ち合いによるデッドロック、終わらない委譲の検出。

## 設計規範

- 概念ごとに正しい実装は1つだけ（SSOT）。新しい実装を入れたら、呼び出し元を移行し、旧実装を削除するところまでを1サイクルで終える。
- 深いモジュールを好む。層を足す前に Deletion Test をする：「この層を消すと複雑さは消えるか、それとも散らばるか」。
- 決めた規範は、Lint・依存ルール・CI で機械的に強制する。

## ライセンス

- 本リポジトリは **AGPL-3.0-only**。
- 新しいソースファイルの先頭には SPDX ヘッダーを入れる：`// SPDX-License-Identifier: AGPL-3.0-only`
- 第三者のコードを取り込むときは、AGPL と両立するライセンス（MIT、BSD、Apache-2.0 など）に限り、著作権表示を残す。

## セキュリティ

- **CI/CD にシークレットは絶対に入れない。** `GITHUB_TOKEN` 以外の資格情報を必要とする仕組み（外部 API キーを使うレビュー bot など）は採用しない。
- ワークフローのアクションはコミット SHA で固定し、`permissions` はジョブごとに最小限。`pull_request_target` は使わない。
- mod から cockpit へ送るのはメタデータだけ（ツールの入力・出力、メッセージ本文は送らない）。
- 外から入るデータ（ソケット、定義ファイル）を読むコードには、大きさ・深さの上限と、壊れた入力のテストを必ず付ける。
- 詳しくは SECURITY.md。

## 技術スタック

- **cockpit 本体（`cmd/cockpit/` と `internal/`）**：Go の TUI。標準ライブラリだけを使い、外部モジュールへの依存はゼロを保つ
  （YAML・端末描画は自前の最小実装。JSON と HTTP は標準ライブラリ）。依存を足す必要が出たら、まず相談する。
  - パッケージ：`event`（電文）・`hub`（セッションと受け箱）・`server`（ソケット）・`yaml`・`defs`（定義）・`graph`・`live`・`sim`・
    `frame`（文字の格子と ANSI / SVG）・`render`・`app`（状態とキー）・`term`（stty）・`fixtures`（見本）
  - 種類の網羅（イベント・役割・線の種類）はコンパイラが確かめてくれないので、`switch` の取りこぼしはテストで押さえる
- **cockpit-bridge（`mod/cockpit-bridge/`）**：各 Claude Code セッションに入れる mod（TypeScript、依存なし）。
  セッションのイベントを cockpit に送り、cockpit からのメッセージを `$.prompt.submit` でプロンプトとして送り込む。
- **通信**：cockpit が開く Unix ソケット（既定 `/tmp/cockpit.sock`、権限 0600）上の HTTP/1.1。
  - `POST /events`：mod → cockpit。本文は `{"session":{"id","cwd"},"event":{"kind",...}}`
  - `GET /inbox?session=<id>&wait=<ms>`：mod が待ち受けるロングポーリング。`{"messages":[...]}` を返す
  - イベントの種類は `internal/event/event.go` と `mod/cockpit-bridge/hooks/register.ts` の `BridgeEvent` を必ず同時に変える

## コマンド

- テスト：`go test -race ./...` と `node --test mod/tests/bridge.test.ts`
  （mod のテストの最後は本物の cockpit を起動して通しで確かめるので、先に `go build -o bin/cockpit ./cmd/cockpit` しておく）
- Lint：`gofmt -l .`（何も出なければよい）と `go vet ./...`
- 手元で試す：README の「手元で試す」を参照
- 画面の見本：`go run ./cmd/cockpit preview <出力先>` で SVG を書き出す。
  UI を変えた PR では、これを `ui-previews` ブランチの `pr-<番号>/` に置いて PR 本文に貼る（main にはコミットしない）。
  `--claude <フォルダ>` を付けると、そのフォルダの実際の定義を SIM で描く
- CI（`.github/workflows/ci.yml`）は上のテストと Lint に加え、外部モジュールの追加検出、shellcheck、zizmor（ワークフローの検査）を行う
- リリース：`mod/cockpit-bridge/.claude-plugin/plugin.json` の `version` を上げてから、同じ版の `v` 付きタグを push する。
  `.github/workflows/release.yml` が macOS / Linux 向けのバイナリ（`scripts/build-release.sh`）と `SHA256SUMS` を作り、
  来歴の証明を付けて GitHub Release に置く。タグとプラグインの版が違えば止まる
- 配布：`install.sh`（Releases から入れる）、`go install`、プラグインは `.claude-plugin/marketplace.json`

## 画面の作り

- 描画は「状態 → フレーム（文字の格子）」の純粋関数（`internal/render`）。端末（`Frame.ToANSI`）と SVG（`Frame.ToSVG`）は同じフレームを変換するだけ。
- 端末の制御は `stty` に任せる（raw モードと画面サイズ）。macOS / Linux 前提。
- `--headless` は画面を使わない行モード（イベントを1行ずつ出力し、標準入力の行を直近のセッションへ送る）。mod の通しテストはこれを使う。
