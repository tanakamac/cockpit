#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
#
# cockpit を GitHub Releases から入れる。Go は要らない。
#
#   curl -fsSL https://raw.githubusercontent.com/tanakamac/cockpit/main/install.sh | sh
#
# 環境変数：
#   COCKPIT_VERSION      入れる版（例: v0.1.0）。省略すると最新版
#   COCKPIT_INSTALL_DIR  入れる場所。省略すると ~/.local/bin
#
# ダウンロードした tar.gz は、同じ Release の SHA256SUMS と照合してから展開する。
# gh があれば、GitHub Actions でビルドされたこと（来歴の証明）も確かめる。
set -eu

repo=tanakamac/cockpit
version=${COCKPIT_VERSION:-latest}
dir=${COCKPIT_INSTALL_DIR:-"$HOME/.local/bin"}

fail() {
  echo "cockpit のインストール: $*" >&2
  exit 1
}

case $(uname -s) in
  Darwin) os=darwin ;;
  Linux) os=linux ;;
  *) fail "対応していない OS です: $(uname -s)（macOS と Linux に対応）" ;;
esac
case $(uname -m) in
  x86_64 | amd64) arch=amd64 ;;
  arm64 | aarch64) arch=arm64 ;;
  *) fail "対応していない CPU です: $(uname -m)" ;;
esac
case $version in
  latest) base=https://github.com/$repo/releases/latest/download ;;
  v[0-9]*) base=https://github.com/$repo/releases/download/$version ;;
  *) fail "COCKPIT_VERSION は v で始めてください: $version" ;;
esac

if command -v curl >/dev/null 2>&1; then
  fetch() { curl -fsSL --proto '=https' --tlsv1.2 -o "$2" "$1"; }
elif command -v wget >/dev/null 2>&1; then
  fetch() { wget -q --https-only -O "$2" "$1"; }
else
  fail "curl か wget が必要です"
fi
if command -v sha256sum >/dev/null 2>&1; then
  sha256() { sha256sum "$1" | cut -d' ' -f1; }
elif command -v shasum >/dev/null 2>&1; then
  sha256() { shasum -a 256 "$1" | cut -d' ' -f1; }
else
  fail "sha256sum か shasum が必要です"
fi

name=cockpit_${os}_${arch}.tar.gz
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

echo "cockpit（$version, $os/$arch）を取得しています"
fetch "$base/$name" "$tmp/$name" || fail "$base/$name を取得できませんでした"
fetch "$base/SHA256SUMS" "$tmp/SHA256SUMS" || fail "SHA256SUMS を取得できませんでした"

want=$(awk -v n="$name" '$2 == n { print $1 }' "$tmp/SHA256SUMS")
[ -n "$want" ] || fail "SHA256SUMS に $name がありません"
got=$(sha256 "$tmp/$name")
[ "$want" = "$got" ] || fail "チェックサムが合いません（期待 $want、実際 $got）"
echo "チェックサムを確認しました"

if command -v gh >/dev/null 2>&1; then
  if gh attestation verify "$tmp/$name" --repo "$repo" >/dev/null 2>&1; then
    echo "来歴の証明を確認しました（$repo の GitHub Actions でビルド）"
  else
    fail "来歴の証明を確認できませんでした。gh attestation verify $name --repo $repo で詳細を見られます"
  fi
fi

tar -xzf "$tmp/$name" -C "$tmp" cockpit
mkdir -p "$dir"
install -m 0755 "$tmp/cockpit" "$dir/cockpit"
echo "$dir/cockpit に入れました：$("$dir/cockpit" version)"

case ":$PATH:" in
  *":$dir:"*) ;;
  *) echo "注意：$dir が PATH にありません。シェルの設定に export PATH=\"$dir:\$PATH\" を足してください" ;;
esac
cat <<'NEXT'

Claude Code 側の mod（cockpit-bridge）は、プラグインとして入れます：
  claude plugin marketplace add tanakamac/cockpit
  claude plugin install cockpit-bridge@cockpit
NEXT
