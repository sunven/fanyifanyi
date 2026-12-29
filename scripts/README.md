# 打包与发布

## 本地构建

在[构建环境](../README.md)中从仓库根目录运行 `./scripts/bundle-gpui.sh`。脚本构建 arm64 发布版，以 ad-hoc 方式签署并检查应用，生成 `fanyifanyi.app`、`fanyifanyi_<版本>_aarch64.dmg` 和 `fanyifanyi.app.tar.gz`。调试包使用 `cargo build --locked -p fanyifanyi` 后接 `./scripts/bundle-gpui.sh --debug`。

发布版使用 `opt-level = "z"` 优化体积，并在链接时裁剪符号。保留默认的并行代码生成和 panic 展开策略。

## CI 构建与缓存

master 推送和 `v*` 标签都会执行格式检查、离线回归测试、Clippy 和打包。只有标签构建才会读取更新签名凭据、验收签名更新包并发布 Release。

测试、Clippy、打包和签名包验收统一使用 release profile 与 `aarch64-apple-darwin` 目标，复用同一套依赖。master 构建保存 Rust 缓存，后续标签构建从默认分支恢复；标签之间的缓存不能互相复用。首次构建或 Rust 工具链变化时仍可能完整编译依赖。发布前先让对应的 master 构建完成，可提高缓存命中机会。

## 准备版本

1. 在 `CHANGELOG.md` 顶部手写新条目，标题沿用 `## [版本号] - 日期` 格式。签名脚本将该条目的正文放入更新提示，没有条目时说明为空。
2. 使用 `./scripts/bump-version.sh 0.1.48` 这样的命令同步 `Cargo.toml` 和 `Cargo.lock`，完成[回归检查](../CONTRIBUTING.md)并提交。版本号使用三段数字。
3. 在干净的 master 分支执行 `./scripts/release.sh 0.1.48`，为已经准备好的版本打本地标签。指定更高版本时脚本先修改并提交两个 Cargo 文件。不带参数时自动递增补丁版本。脚本保留手写变更日志。
4. 只有在确认推送时才会将 master 和标签一起推送至 origin。推送 `v*` 标签会触发[正式发布工作流](../.github/workflows/release.yml)。已有标签不能再次创建。

## 签名和发布检查

更新签名沿用旧客户端信任的 `assets/updater.pub` 和原有 CI Secrets。`TAURI_SIGNING_PRIVATE_KEY` 是 Base64 包装的 Minisign 私钥，`TAURI_SIGNING_PRIVATE_KEY_PASSWORD` 是其口令。不要把私钥放入仓库或写进命令历史。轮换密钥之前需先处理已安装客户端对旧公钥的信任关系。

曾被 Git 跟踪的签名材料即使从当前版本移除，仍可能留在历史和其他副本中。先在发布凭据管理环境中核对签名记录的来源。如果它用于当前发布，需配套更换 CI 凭据和应用内的公钥，验证新安装包及后续更新，并通过可信渠道通知用户手动安装。已安装的客户端只信任旧公钥，无法自动验证新密钥签出的包。清理 Git 历史应另行协调，已经流出的副本无法收回。

工作流核对标签与 Cargo 版本，执行格式、测试和 Clippy 检查，然后打包。签名步骤需要 `minisign`、`jq` 和 macOS 系统工具。下列命令使用已在隔离环境中注入的签名凭据。不要用临时密钥签署正式产物。

```sh
export BUNDLE_DIR="$PWD/target/aarch64-apple-darwin/release/bundle"
./scripts/sign-update.sh "$BUNDLE_DIR"
cargo test --locked --release --target aarch64-apple-darwin -p fanyifanyi -- --ignored --exact updater::tests::signed_release
```

签名脚本从压缩包读取版本，检查标签，签名并用公钥复核，生成 `fanyifanyi.app.tar.gz.sig` 和 `latest.json`。客户端测试检查 `darwin-aarch64` 的下载地址、版本、签名、临时安装与损坏包拒绝。通过后，工作流将 DMG、更新压缩包、签名和清单发布到同一个 GitHub Release。

应用启动后检查最新 Release 中的 `latest.json`。下载完毕先验签，再检查应用标识、版本、可执行文件、arm64 架构和代码签名，随后在应用所在目录原子替换并重启。应用需要安装在可写位置，不能从只读 DMG 内更新。更新签名与 Apple Developer ID 签名、公证相互独立，当前流程未配置后两项。
