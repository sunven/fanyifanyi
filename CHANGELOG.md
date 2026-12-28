# Changelog

All notable changes to this project will be documented in this file.

## [0.1.48] - 未发布

- Apple Silicon Mac 桌面版改用 GPUI，新增可调整大小的双栏、历史侧栏和独立设置窗口。
- 翻译和查词按需请求，支持临时切换引擎。关闭主窗口后仍可通过菜单栏和快捷键使用翻译。
- 首次启动自动导入旧版模型配置，保留历史、收藏和快捷键。升级前请退出旧版。

## [0.1.45] - 2026-10-30

### Features

- Remove agents

## [0.1.43] - 2026-10-09

### Features

- Add agent

## [0.1.40] - 2026-09-28

### Features

- Remote skills
- Disable inline writing suggestions in source text box

## [0.1.39] - 2026-09-22

### Features

- Add skill

## [0.1.38] - 2026-07-19

### Miscellaneous Tasks

- Update package manager and adjust workspace configuration

## [0.1.37] - 2026-07-17

### Bug Fixes

- **storage**: Avoid macOS Keychain permission prompts
- **translate**: Recover from transient Google rate limits
- **screenshot**: Tie overlays to the main-window lifetime
- **screenshot**: Prevent main-window flash before selection
- **screenshot**: Keep translations visible in short overlays

### Features

- Add new agents for product management and feedback synthesis

### Miscellaneous Tasks

- **release**: Simplify routine patch releases

## [0.1.31] - 2026-05-09

### Features

- Add .omx directory to .gitignore

## [0.1.30] - 2026-05-07

### Features

- Add copy button for translation results
- **updater**: Refactor updater JSON format to comply with Tauri v2 specifications
- Add ultragoal, ultraqa, ultrawork, visual-ralph, wiki, and worker skills
- **release**: Enhance release workflow with improved error handling and asset uploads

## [0.1.29] - 2026-04-29

### Features

- Add skip version button in settings for update management
- Make settings page header sticky on scroll
- Enhance settings page with skip version button functionality
- Add api key visibility toggles

### Miscellaneous Tasks

- Openspec

## [0.1.28] - 2026-03-04

### Bug Fixes

- Correct JSON escaping for release notes in updater

## [0.1.27] - 2026-02-28

### Bug Fixes

- Update Textarea class for improved styling and overflow handling

## [0.1.26] - 2026-02-04

### Features

- 更新说明支持 markdown 格式渲染

## [0.1.25] - 2026-02-04

### Miscellaneous Tasks

- Update package manager to pnpm@9.15.9 in package.json

## [0.1.24] - 2026-02-04

### Miscellaneous Tasks

- **release**: Update release workflow and dependencies

## [0.1.23] - 2026-02-04

### Features

- **updater**: Enhance error handling and add retry mechanism

## [0.1.22] - 2026-02-04

### Miscellaneous Tasks

- Remove outdated OpenSpec documentation and commands
- Add logging capabilities with tauri-plugin-log
- **release**: Enhance release workflow and update updater endpoint
- Remove unused logger import from Settings component

## [0.1.21] - 2026-02-03

### Miscellaneous Tasks

- Update dependencies in Cargo.lock

## [0.1.19] - 2026-02-03

### Bug Fixes

- Update updater endpoint in tauri configuration

## [0.1.17] - 2026-02-03

### Miscellaneous Tasks

- Update dependencies in Cargo.lock

## [0.1.16] - 2026-02-03

### Bug Fixes

- Update public key in tauri configuration

### Miscellaneous Tasks

- Remove Tauri signing requirements for simplified CI
- Remove updater pubkey (no signing)

## [0.1.15] - 2026-02-03

### Bug Fixes

- Update public key in tauri configuration

## [0.1.14] - 2026-02-03

### Miscellaneous Tasks

- Update dependencies in Cargo.lock

## [0.1.13] - 2026-02-03

### Refactor

- Simplify update handling and remove unused dialogs

## [0.1.12] - 2025-12-19

### Bug Fixes

- Enable updater artifacts generation in Tauri build

## [0.1.11] - 2025-12-19

### Miscellaneous Tasks

- Improve release workflow and remove unused script

## [0.1.10] - 2025-12-19

### Bug Fixes

- Correct tar command syntax in release workflow

## [0.1.9] - 2025-12-19

### Bug Fixes

- Update cargo.lock

## [0.1.8] - 2025-12-19

### Bug Fixes

- Update
- Build

## [0.1.7] - 2025-11-14

### Features

- Integrate Tailwind Typography plugin to enhance Streamdown list styles
- Integrate Tailwind Typography plugin to enhance Streamdown list styles
- 添加 API Key 显示/隐藏切换功能，提升用户体验

## [0.1.6] - 2025-11-11

### Features

- **app**: Add app version display in Settings page

### Miscellaneous Tasks

- **ci**: Disable Linux builds in GitHub Actions

## [0.1.5] - 2025-11-11

### Bug Fixes

- **updater**: Fix auto-update check errors

## [0.1.4] - 2025-11-11

### Miscellaneous Tasks

- **test**: Update test setup configuration
- **test**: Update global window mock in test setup

## [0.1.3] - 2025-11-11

### Bug Fixes

- **ci**: Replace deprecated actions/create-release with gh CLI

### Miscellaneous Tasks

- **scripts**: Remove deprecated manual build and release scripts

## [0.1.2] - 2025-11-11

### Miscellaneous Tasks

- Initial commit - fanyifanyi desktop translation app
- **config**: Remove GPT-4o Mini default model configuration
