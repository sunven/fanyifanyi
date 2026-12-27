#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
version=${1:-}
if [[ $# != 1 || ! "$version" =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]]; then
  echo "用法: $0 MAJOR.MINOR.PATCH" >&2
  exit 1
fi
sed -i '' "/^\[workspace.package\]/,/^\[/s/^version = .*/version = \"$version\"/" Cargo.toml
cargo update --workspace --offline
[[ $(cargo pkgid --locked -p fanyifanyi) == *@"$version" ]]
