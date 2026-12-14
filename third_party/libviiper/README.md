# libVIIPER v0.7.0-asb14 来源与构建

- 上游：[Alia5/VIIPER v0.7.0](https://github.com/Alia5/VIIPER/tree/6b71b148a2243fab77ee1a46f4e22e00bd7d5a04)，提交 `6b71b148a2243fab77ee1a46f4e22e00bd7d5a04`。此目录的 ZIP 由该提交的 `git archive` 产生。
- 补丁：[ReynArts/ApexSenseBridge](https://github.com/ReynArts/ApexSenseBridge/blob/35a2537619dfb385b04c3fcc4bba538c71308718/third_party/viiper-patches/viiper-v0.7.0-asb.patch)，提交 `35a2537619dfb385b04c3fcc4bba538c71308718`，SHA-256 `A9C1CDB6D896F8A4248818BEDC6D8558363C4AF83E700D4BCF1B3599A2A40DAC`。与 Fusion 参考包的 asb13 补丁不同，未使用 Fusion 补丁。
- 上游构建参考：[build-libviiper-windows.ps1](https://github.com/ReynArts/ApexSenseBridge/blob/35a2537619dfb385b04c3fcc4bba538c71308718/scripts/build-libviiper-windows.ps1)。
- Go 1.26.5 Windows x64 ZIP SHA-256：`97E6B2A833B6D89F9FF17D25419AC0A7E3B482A044E9AB18CDEF834BD834FD38`；LLVM-MinGW 20260826 UCRT x64 ZIP SHA-256：`AE601F4E0F72BBDF441AD2DF8BB16F037E2E9251559EA6B37B4057AEF39C06C3`。Go 依赖由上游 `go.mod` 和 `go.sum` 锁定。 `viiper-go-proxy.zip` 保存 Windows x64 DLL 及所列测试实际使用的七个 Go 模块源码（含模块自带的许可），Build.ps1 默认使用该本地包。
- 本地旧 DLL 的 Go 构建 ID 为 `asb-libviiper-v0.7.0-asb14`，带 ApexSenseBridge 签名。两次重编得出同一未签名文件。排除 PE 校验和、证书目录记录及签名证书块后，旧 DLL 与新文件逐字节一致：SHA-256 为 `93d039d85e66d3944e0b22a2b29fc82dbda6599191be3e36b59949c78d925177`。验证不修改任一文件，也不验证证书信任。
- 上游许可证为 GPL-3.0。许可证及版权信息保留。发布新 DLL 时应同时提供此处的源码、补丁、构建脚本和发布要求的对应依赖源码，不能仅发布二进制。

Windows x64，在安装或解压上述工具链后：

```powershell
./Build.ps1 -GoExe C:/toolchain/go/bin/go.exe -ClangExe C:/toolchain/llvm-mingw/bin/clang.exe -OutputDirectory C:/build/bth-libviiper
```

默认先跑 DualSense 与 USB 服务测试。脚本输出到指定的独立目录并保留打补丁后的源码，不修改 BT-Haptics 发布资源。

使用 `python Verify-Pe.py <旧的签名 DLL> <新编 DLL>` 复核 PE 内容一致性。
