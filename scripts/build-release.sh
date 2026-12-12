#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
#
# リリース用のバイナリを作る：scripts/build-release.sh <版> <出力先>
# 出力：cockpit_<os>_<arch>.tar.gz（中身は cockpit・LICENSE・README.md）と SHA256SUMS。
# 名前に版を入れないので、releases/latest/download/<名前> で最新版を取れる。
set -eu

version=${1:?版を指定してください（例: v0.1.0）}
out=${2:-dist}
case $version in
  v[0-9]*) ;;
  *) echo "版は v で始めてください: $version" >&2; exit 1 ;;
esac

rm -rf "$out"
mkdir -p "$out"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

for target in darwin/arm64 darwin/amd64 linux/arm64 linux/amd64; do
  os=${target%/*}
  arch=${target#*/}
  name=cockpit_${os}_${arch}
  mkdir -p "$work/$name"
  CGO_ENABLED=0 GOOS=$os GOARCH=$arch go build -trimpath \
    -ldflags "-s -w -X main.version=$version" \
    -o "$work/$name/cockpit" ./cmd/cockpit
  cp LICENSE README.md "$work/$name/"
  # 同じソースから同じ tar.gz ができるよう、時刻と所有者をそろえる。
  tar -C "$work/$name" --sort=name --owner=0 --group=0 --numeric-owner --mtime='1970-01-01 00:00:00Z' \
    -cf - cockpit LICENSE README.md | gzip -n > "$out/$name.tar.gz"
done

(cd "$out" && sha256sum cockpit_*.tar.gz > SHA256SUMS)
ls -l "$out"
