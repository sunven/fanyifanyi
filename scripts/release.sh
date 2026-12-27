#!/bin/bash
# 缺省递增补丁版本。指定当前版本时可直接为已准备的提交打标签。
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -n $(git status --porcelain) || $(git branch --show-current) != master ]]; then
  echo "请在干净的 master 分支上准备发布。" >&2
  exit 1
fi
current=$(cargo pkgid --locked -p fanyifanyi)
current=${current##*@}
IFS=. read -r major minor patch <<< "$current"
version=${1:-$major.$minor.$((patch + 1))}
if [[ $# -gt 1 || ! "$version" =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]]; then
  echo "用法: $0 [MAJOR.MINOR.PATCH]" >&2
  exit 1
fi
if git rev-parse --verify --quiet "refs/tags/v$version" >/dev/null; then
  echo "标签 v$version 已存在。" >&2
  exit 1
fi
if [[ "$version" != "$current" ]]; then
  IFS=. read -r a b c <<< "$version"
  if (( a < major || (a == major && b < minor) || (a == major && b == minor && c < patch) )); then
    echo "新版本须高于 ${current}。" >&2
    exit 1
  fi
  ./scripts/bump-version.sh "$version"
  git add Cargo.toml Cargo.lock
  git commit -m "Prepare v$version so existing clients can detect the update" \
    -m "Constraint: The workspace and update manifest must use the same version.
Tested: cargo pkgid --locked -p fanyifanyi"
fi
git tag -a "v$version" -m "Release v$version"
if read -r -p "推送 master 和 v${version}，触发正式发布？(y/N) " reply && [[ $reply =~ ^[Yy]$ ]]; then
  git push --atomic origin master "refs/tags/v$version"
else
  echo "已创建本地标签，未推送。"
fi
