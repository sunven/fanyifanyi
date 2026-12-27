# 在同一仓库中并行迁移到 GPUI

为逐项验证 [ADR 0007](0007-migrate-the-desktop-app-to-gpui.md) 要求的功能和升级兼容性，在同一仓库保留可运行的 Tauri 版作为对照，完整回归通过后再移除。旧版直接检查最新发布，用户可能跳过过渡版，因此 GPUI 版须支持直接升级，一次性迁移失败时保留原数据，成功后不重复导入。

## 工程边界

采用 Cargo Workspace，让翻译规则可独立测试，并将 macOS 系统接口集中在一处。

- `crates/core` 负责翻译、词典、历史和配置，独立于 Tauri 和 GPUI。
- `crates/platform` 负责本地 OCR、划词取词、全局快捷键和其他系统集成。
- `crates/app` 负责应用入口、窗口和交互。使用 GPUI 与 Longbridge 的 GPUI Component，复用输入框等基础控件，自定义主题与业务界面。
