#!/bin/bash
# 签署已经打包的 macOS 更新，保持旧客户端使用的 Base64 封装格式。
set -euo pipefail
umask 077
key=${TAURI_SIGNING_PRIVATE_KEY:?缺少更新签名密钥}
password=${TAURI_SIGNING_PRIVATE_KEY_PASSWORD:-}
unset TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PASSWORD
out=${1:?请指定打包输出目录}
archive="$out/fanyifanyi.app.tar.gz"
version=$(tar -xOzf "$archive" fanyifanyi.app/Contents/Info.plist | plutil -extract CFBundleShortVersionString raw -)
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ || ${GITHUB_REF_NAME:-v$version} != "v$version" ]]; then
  echo "应用版本 $version 与发布标签不匹配" >&2
  exit 1
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
printf '%s' "$key" | base64 -D > "$tmp/signing.key"
base64 -D -i "$(dirname "$0")/../assets/updater.pub" > "$tmp/public.key"
printf '%s\n' "$password" | minisign -S -s "$tmp/signing.key" -m "$archive" -x "$tmp/signature"
minisign -V -p "$tmp/public.key" -m "$archive" -x "$tmp/signature"
base64 -i "$tmp/signature" > "$archive.sig"
notes=$(awk -v header="## [$version]" '/^## / { if (show) exit; show = index($0, header) == 1; next } show && NF' "$(dirname "$0")/../CHANGELOG.md")
jq -n --arg notes "$notes" --arg version "$version" --arg date "$(date -u +%FT%TZ)" \
  --arg signature "$(cat "$archive.sig")" \
  --arg url "https://github.com/sunven/fanyifanyi/releases/download/v$version/fanyifanyi.app.tar.gz" \
  '{version: $version, notes: $notes, pub_date: $date, platforms: {"darwin-aarch64": {url: $url, signature: $signature}}}' > "$out/latest.json"
