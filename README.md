# 翻译翻译 · fanyifanyi

面向 Apple Silicon Mac 的中英翻译和英文查词应用，使用 Rust、GPUI 和 GPUI Component 构建。

## 安装与升级

打开对应版本的 `fanyifanyi_<版本>_aarch64.dmg`，将 `fanyifanyi.app` 拖入「应用程序」。首次使用无需配置 AI 密钥，默认使用 Google 翻译。可在设置中改为 Microsoft 或配置兼容 Chat Completions 的 AI 模型。

从旧版升级前按 ⌘Q 完全退出旧版。首次启动会读取旧版存储中的模型配置，保留模型 ID、已有密钥、历史、收藏和快捷键。迁移完成后使用新配置，不再重复导入。若读取失败，应用会提示如何处理，并保留原始文件。新版每个数据目录只允许一个实例运行。旧版也使用同一目录，升级时请先退出旧版。

当前本地包使用 ad-hoc 代码签名，未经 Apple 公证。更新包另有独立的签名验证流程，见[打包与发布](scripts/README.md)。

## 使用

| 操作 | 默认快捷键 | 行为 |
| --- | --- | --- |
| 主窗口查询 | ⌘Enter | 立即翻译或查词。也可在停止输入 500 毫秒后自动查询 |
| 划词翻译 | ⌃⌥D | 读取其他应用中的选中文字，需要辅助功能权限 |
| 复制后快捷翻译 | ⌃⌥C | 读取已复制的文字，显示快捷翻译浮窗 |
| 截图翻译 | ⌃⌥T | 框选英文区域，按回车识别并翻译，需要屏幕录制权限 |
| 设置 | ⌘, | 管理引擎、模型和全局快捷键，检查更新 |
| 退出 | ⌘Q | 退出应用并注销快捷键 |

- 红色关闭按钮隐藏主窗口，全局快捷键继续生效。点击 Dock 中的应用图标，或选择「fanyifanyi」→「显示主窗口」，可重新打开主窗口。
- 翻译与词典共用原文。输入区和结果区可分别复制。临时切换引擎只影响当前原文。
- 按 Esc 关闭快捷翻译浮窗或取消截图。截图阅读浮层可切换原图与译文，返回译文时保留阅读位置。
- 历史侧栏支持搜索、收藏、删除和关闭自动保存。普通记录最多保留 30 天、500 条。清空普通历史时保留收藏。

## 数据与联网

翻译原文会发送给选中的引擎。远程 AI 模型地址必须使用 HTTPS，本机回环地址可使用 HTTP。截图在本机通过 Vision 识别，只有识别出的文字发给翻译服务。词典查询发送给有道，不写入翻译历史。划词失败时不会读取剪贴板。在线服务可能限流，遇到 HTTP 429 可稍后重试或临时切换引擎。

数据保存在 `~/Library/Application Support/com.fanyifanyi.app/`。模型元数据与密钥分别存放在 `ai-config-v1.json` 和 `secrets.json`，新写入文件的权限为 `0600`。密钥文件是本地明文，请勿分享。启动正式应用包时会检查 GitHub Release，之后每 24 小时检查一次。手动选择「安装并重启」后才下载。

## 从源码构建

准备 Apple Silicon Mac、Xcode 命令行工具、Rust 1.94 或更高版本和 `aarch64-apple-darwin` 目标。使用 rustup 时可执行 `rustup target add aarch64-apple-darwin`。在仓库根目录运行以下命令。

```sh
cargo build --locked -p fanyifanyi
./scripts/bundle-gpui.sh --debug
./scripts/bundle-gpui.sh
```

发布构建输出到 `target/aarch64-apple-darwin/release/bundle/`。调试包位于 `target/debug/bundle/`。开发时可用独立目录运行，隔离配置、历史和密钥，同时跳过旧数据导入和更新检查。

```sh
FANYIFANYI_DATA_DIR="$(mktemp -d)" cargo run --locked -p fanyifanyi
```

独立目录仍会注册全局快捷键，翻译和查词仍会联网。检查与测试命令见[贡献指南](CONTRIBUTING.md)。

## 代码结构

- `crates/core` 实现引擎、词典、历史和模型配置。
- `crates/platform` 集中处理 macOS 窗口、取词、快捷键、截图、OCR、旧配置读取与应用替换。
- `crates/app` 实现 GPUI 界面、交互、请求管理和更新流程。

另见[产品术语](GLOSSARY.md)、[迁移设计](docs/adr/0007-migrate-the-desktop-app-to-gpui.md)和[验收记录](docs/plans/2026-12-26-gpui-migration.md)。
