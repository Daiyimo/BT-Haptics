# 参与贡献

感谢为 BT-Haptics 做贡献。本项目使用 GPL-3.0 许可证；`src/BT-Haptics.Core/Native` 中的第三方二进制组件另有许可，见 `THIRD_PARTY_NOTICES.md`。

## 开发环境

- Windows 10/11 x64
- .NET 8 SDK（版本由 `global.json` 指定）
- Rust 1.95.0（MSVC，版本由 `engine/rust-toolchain.toml` 锁定，支持 Rust 2024）
- Node.js 24（仅运行前端测试）
- Visual Studio C++ 构建工具与 Windows SDK

## 常用命令

```powershell
dotnet restore BT-Haptics.sln
dotnet test BT-Haptics.sln -c Release
dotnet build BT-Haptics.sln -c Release
node --test "tests/web/*.test.mjs"

cd engine
cargo fmt --all -- --check
cargo clippy --locked -- -D warnings
cargo test --locked
```

完整发布：

```powershell
.\tools\publish.ps1
```

## 提交前检查

1. 本次改动对应的 .NET 测试、Rust 测试与前端测试通过。
2. `cargo fmt --check` 与 `cargo clippy -- -D warnings` 通过。
3. 不提交密钥、个人配置、日志、构建产物或 `.tools/` 内容。
4. 修改协议、DSP、驱动或设备输出时，补充对应测试；仅靠真实硬件验证不足以替代回归测试。
5. 修改前端时，确认模块拆分后无控制台错误，并用浏览器走一遍主要交互。

## 代码约定

- 跟随现有命名、文件组织和中文用户提示风格。
- 实时音频路径避免无界分配、阻塞 I/O 和依赖外部服务。
- 本地 API 的 Host/Origin 校验和修改请求标记不能被移除。
- 驱动安装、卸载等破坏性操作必须保留明确确认与互斥保护。
- 不为未出现的需求提前引入框架、缓存或抽象层。

## 合并请求

PR 描述应包含：改动目的、验证命令与结果、影响的设备/系统，以及未验证项。涉及第三方组件时同时更新许可声明。
