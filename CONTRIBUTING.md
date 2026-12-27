# 贡献指南

请先阅读[构建说明](README.md)和[产品术语](GLOSSARY.md)。在 Apple Silicon Mac 上从仓库根目录运行检查。使用 rustup 时可通过 `rustup component add rustfmt clippy` 安装检查工具。

```sh
cargo fmt --all -- --check
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
```

默认测试使用本地样本和模拟服务，包含实际的 macOS Vision OCR 与临时应用包替换测试。单独执行下列命令会将固定样本发送给 Google、Microsoft 和有道。

```sh
cargo test --locked -p fanyi-core engine::tests::live_ -- --ignored --test-threads=1
```

仅在已有签名清单时运行[更新包验收](scripts/README.md)。开发和回归使用独立数据目录、合成文本和临时密钥，避免覆盖日常配置或暴露真实数据。

## 提交与评审

按 `AGENTS.md` 的 Lore 约定在提交首行写明改动原因，按需使用 `Tested` 和 `Not-tested` 等 Git trailers 记录验证范围。提交前检查 `git diff --check` 和新增文件清单。涉及系统权限、升级兼容性或用户数据的变更，请说明测试环境、失败时的行为及尚未覆盖的场景。
