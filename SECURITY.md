# セキュリティ

## 脆弱性の報告

公開の Issue には書かず、GitHub の **Security → Report a vulnerability**（非公開の脆弱性報告）から知らせてください。

## 何を守っているか

cockpit は、手元のマシンで動く Claude Code のセッションを見て、そこへ文を送り込む道具です。
「同じユーザーのセッションを操作できる」こと自体が強い権限なので、次を前提にしています。

| 対象 | 方針 |
|---|---|
| 通信路 | TCP は使わず、Unix ソケットだけ。ソケットは作成直後に権限 0600（自分のユーザーだけ）にする。作成から権限変更までのごく短い隙間をなくすため、権限 0700 の専用フォルダの中に置く形へ移行予定 |
| 送り込める文 | ソケットに書き込める＝そのユーザー本人と同等とみなす。ほかのユーザーや別マシンからは届かない |
| mod が送る情報 | イベントの種類、エージェントの種類と名前、ツール名と成否、作業フォルダだけ。ツールの入力・出力やメッセージ本文は送らない |
| 入力の検査 | HTTP はヘッダー 16 KiB・本文 4 MiB まで。JSON は入れ子 256 段まで。読み取りは 5 秒で打ち切る |
| 外部依存 | cockpit は Go の標準ライブラリだけ。mod も依存なし（CI で外部モジュールの追加を検出する） |

## CI/CD

- **シークレットは使わない。** ワークフローは `GITHUB_TOKEN` 以外の資格情報を一切参照しない。
- アクションはタグではなくコミット SHA で固定し、Dependabot で更新する。
- 権限は既定で無し（`permissions: {}`）にし、ジョブごとに最小限だけ与える。
- `pull_request_target` は使わない。チェックアウトでは資格情報を残さない（`persist-credentials: false`）。
- ワークフロー自体の危険な書き方は [zizmor](https://docs.zizmor.sh/) で検査する。
- コードは CodeQL（Go、JavaScript/TypeScript、GitHub Actions）でスキャンする。

## 配布物

- リリースは `v` 付きタグの push でだけ作られる。ビルドは書き込み権限のないジョブで行い、Release を作るジョブだけが
  `contents: write` を持つ（`GITHUB_TOKEN`。保存されたシークレットではない）。
- 配布する tar.gz には [artifact attestation](https://docs.github.com/actions/security-for-github-actions/using-artifact-attestations)（来歴の証明）を付ける。
  OIDC で署名するので鍵を保存しない。`gh attestation verify <ファイル> --repo tanakamac/cockpit` で確かめられる。
- ビルドは再現できる（`-trimpath`、時刻と所有者をそろえた tar）。同じタグからは同じ `SHA256SUMS` ができる。
- `install.sh` は HTTPS だけで取得し、`SHA256SUMS` と照合してから入れる。gh があれば来歴の証明も確かめ、合わなければ入れない。
  管理者権限は使わない（既定の入れ先は `~/.local/bin`）。
