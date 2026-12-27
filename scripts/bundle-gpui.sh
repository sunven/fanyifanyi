#!/bin/bash
# 本地打包。--debug 复用 cargo build -p fanyifanyi 生成的调试程序。
# 仅使用 ad-hoc 代码签名，发布更新时还需单独签署 darwin-aarch64 更新包。
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ $# -gt 1 || ($# -eq 1 && $1 != --debug) ]]; then
  echo "用法: $0 [--debug]" >&2
  exit 2
fi

target=$(cargo metadata --format-version 1 --no-deps --locked | plutil -extract target_directory raw -)
package=$(cargo pkgid --locked -p fanyifanyi)
version=${package##*@}
if [[ ${1:-} == --debug ]]; then
  build="$target/debug"
else
  cargo build --locked --release --target aarch64-apple-darwin -p fanyifanyi
  build="$target/aarch64-apple-darwin/release"
fi
binary="$build/fanyifanyi"
if [[ ! -x "$binary" || $(lipo -archs "$binary") != arm64 ]]; then
  echo "需要 Apple Silicon 可执行文件: $binary" >&2
  exit 1
fi

out="$build/bundle"
mkdir -p "$out"
stage=$(mktemp -d "$out/.gpui.XXXXXX")
trap 'rm -rf "$stage"' EXIT
contents="$stage/image/fanyifanyi.app/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources"
install -m 755 "$binary" "$contents/MacOS/fanyifanyi"
cp -X assets/icon.icns "$contents/Resources/icon.icns"
cat > "$contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>com.fanyifanyi.app</string>
  <key>CFBundleName</key><string>fanyifanyi</string>
  <key>CFBundleExecutable</key><string>fanyifanyi</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleIconFile</key><string>icon.icns</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF
plutil -lint "$contents/Info.plist"
codesign --force --sign - "$stage/image/fanyifanyi.app"
codesign --verify --strict "$stage/image/fanyifanyi.app"

COPYFILE_DISABLE=1 tar -czf "$stage/fanyifanyi.app.tar.gz" -C "$stage/image" fanyifanyi.app
ln -s /Applications "$stage/image/Applications"
dmg="fanyifanyi_${version}_aarch64.dmg"
hdiutil create -volname fanyifanyi -srcfolder "$stage/image" -format UDZO "$stage/$dmg"
hdiutil verify -quiet "$stage/$dmg"

if [[ -e "$out/fanyifanyi.app" ]]; then
  mv "$out/fanyifanyi.app" "$stage/previous.app"
fi
mv "$stage/image/fanyifanyi.app" "$stage/fanyifanyi.app.tar.gz" "$stage/$dmg" "$out/"
echo "打包完成: $out"
