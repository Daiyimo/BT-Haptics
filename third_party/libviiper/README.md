# libVIIPER v0.7.0-asb14 来源与构建

- 上游：[Alia5/VIIPER v0.7.0](https://github.com/Alia5/VIIPER/tree/6b71b148a2243fab77ee1a46f4e22e00bd7d5a04)，提交 `6b71b148a2243fab77ee1a46f4e22e00bd7d5a04`。此目录的 ZIP 由该提交的 `git archive` 产生。
- 补丁：[ReynArts/ApexSenseBridge](https://github.com/ReynArts/ApexSenseBridge/blob/35a2537619dfb385b04c3fcc4bba538c71308718/third_party/viiper-patches/viiper-v0.7.0-asb.patch)，提交 `35a2537619dfb385b04c3fcc4bba538c71308718`，SHA-256 `A9C1CDB6D896F8A4248818BEDC6D8558363C4AF83E700D4BCF1B3599A2A40DAC`。与 Fusion 参考包的 asb13 补丁不同，未使用 Fusion 补丁。
- 本地日志补丁 `bth-sized-log.patch` 的 SHA-256 为 `3B5A3C01C1DFC6DDE34AEE1536FF3FF1F6B5208C6F95F0707809C626535C5D20`。Rust 引擎使用带长度的新入口，旧 DLL 需要从此处重新构建。
- 上游构建参考：[build-libviiper-windows.ps1](https://github.com/ReynArts/ApexSenseBridge/blob/35a2537619dfb385b04c3fcc4bba538c71308718/scripts/build-libviiper-windows.ps1)。
- Go 1.26.12 Windows x64 ZIP SHA-256：`9C7CCEFACCC9865CC5493FB02F6EDDC053D45ACBC6E86F30AB6C400613D7FCF4`（对照 https://go.dev/dl/?mode=json 并核对了本机下载的 ZIP）；LLVM-MinGW 20260826 UCRT x64 ZIP SHA-256：`AE601F4E0F72BBDF441AD2DF8BB16F037E2E9251559EA6B37B4057AEF39C06C3`。Go 依赖由上游 `go.mod` 和 `go.sum` 锁定。默认使用 viiper-go-sources.zip，内含构建 DLL 和相关测试所需的七个 Go 模块的依赖源码与许可。
- Go 1.26.12 重建：`Build.ps1` 要求 `go version go1.26.12 windows/amd64`，默认使用 `-mod=vendor` 且禁用 Go 网络访问；先运行 `go test -mod=vendor ./device/dualsense/... ./internal/server/usb/...`，再以 `-buildmode=c-shared -trimpath -buildvcs=false -ldflags=-s -w -buildid=asb-libviiper-v0.7.0-asb14` 构建。两次独立输出目录的构建均通过上述两组测试，得到同一未签名（NotSigned）`libVIIPER.dll`，SHA-256 为 `6BBB42AD59D633EC48744DBF373DCBFAB323C9A338921BC0CA3D6C92332FB8B3`，大小 3,863,040 字节。当前 `tools/publish-local.ps1`、`tools/package-bridge-web-lab.ps1`、`tools/publish-github-exe.ps1` 只接受这一哈希。
- 历史（已不列入允许值）：旧签名 DLL 与 Go 1.26.5 重建文件的 PE 内容等价性验证见 `Verify-Pe.py`；排除 PE 校验和、证书目录记录及签名证书块后，归一化内容的 SHA-256 为 `93d039d85e66d3944e0b22a2b29fc82dbda6599191be3e36b59949c78d925177`。Go 1.26.5 的 vendor 重建未签名文件 SHA-256 为 `9E6B951A7DA0463AE28A983EB6F79B0D2C6BFB561C8A59AF001E7E9A451624BF`。这两项旧哈希仅用于复核历史产物；旧工具链 Go 1.26.5 Windows x64 ZIP 的 SHA-256 为 `97E6B2A833B6D89F9FF17D25419AC0A7E3B482A044E9AB18CDEF834BD834FD38`。`Verify-Pe.py` 中的 `EXPECTED` 仍是旧签名 DLL 的历史对照值，不用于校验 Go 1.26.12 的新产物。

## 修改与许可声明

BT-Haptics 于 2026-12-16 纳入并应用 [ApexSenseBridge 的 ASB14 补丁](https://github.com/ReynArts/ApexSenseBridge/tree/35a2537619dfb385b04c3fcc4bba538c71308718/third_party/viiper-patches)（本仓库提交 `086468c`），修改 VIIPER v0.7.0 的 DualSense 描述符、输入与反馈、回环限制和 Windows 自动挂接等。上游差异见 `viiper-v0.7.0-asb14.patch`。2026-12-21，BT-Haptics 在 Rust 调用端限定 IPv4 回环，并在原补丁之后应用 `bth-sized-log.patch`，为 `lib/viiper/server.go` 增加携带缓冲区字节数的日志回调入口 `NewUSBServerBTHLoopbackV1`。保留原始 ASB14 接口和上游补丁。

VIIPER © 2025–2026 Peter Repukat。VIIPER 和 [ApexSenseBridge](https://github.com/ReynArts/ApexSenseBridge/blob/35a2537619dfb385b04c3fcc4bba538c71308718/LICENSE) 上游均声明 GPL-3.0-or-later，本次采用 GPL 第 3 版。上游原文 `VIIPER-NOTICE.txt`、`ApexSenseBridge-LICENSE.txt` 在源码包的 `third_party/libviiper/licenses/` 和许可包的 `libviiper/` 中。项目自有代码的许可选择不改变上游文件的许可范围。

发布新 DLL 时应同时提供此处的源码、补丁、构建脚本和发布要求的对应依赖源码，不能仅发布二进制。

Windows x64，在安装或解压上述工具链后：

```powershell
./Build.ps1 -GoExe C:/toolchain/go/bin/go.exe -ClangExe C:/toolchain/llvm-mingw/bin/clang.exe -OutputDirectory C:/build/bth-libviiper
```

本次将原始模块缓存移出当前索引。缓存中的 x/sys 含签名验证测试程序 windows/testdata/ev-signed-file.exe。新归档取自对应版本打补丁后用 go mod vendor -e 导出的 vendor 目录，仅供 Windows x64 共享库及下列两组测试使用，未包含上游托盘程序和更新器的依赖。默认禁用 Go 网络访问，使用 -mod=vendor。Go 1.26.12 的两次本地 vendor 构建 SHA-256 均为 `6BBB42AD59D633EC48744DBF373DCBFAB323C9A338921BC0CA3D6C92332FB8B3`；Go 1.26.5 的历史 vendor 构建哈希为 `9E6B951A7DA0463AE28A983EB6F79B0D2C6BFB561C8A59AF001E7E9A451624BF`（见上）。Go 的 vendor 构建信息不写各依赖的 h1 值，因此不能沿用旧哈希校验新工具链产物，打包脚本直接比对 Go 1.26.12 重建哈希。

需要复核旧签名 DLL 时，可使用 -LocalModules 指向同目录中已有的原始 viiper-go-proxy.zip，或使用 -OnlineModules 由 Go 按 go.sum 还原。这两条路径此前的成功结果属于 Go 1.26.5 历史记录（此前直连 proxy.golang.org 超时）；Go 1.26.12 下只执行了默认 vendor 路径的构建与测试，未重新验证 -LocalModules 或 -OnlineModules。旧打包脚本曾接受的两个历史哈希为：`93d039d85e66d3944e0b22a2b29fc82dbda6599191be3e36b59949c78d925177`（与旧签名 DLL 归一化 PE 内容一致的未签名重建）和 `9E6B951A7DA0463AE28A983EB6F79B0D2C6BFB561C8A59AF001E7E9A451624BF`（Go 1.26.5 vendor 重建）；均属历史。

默认先跑 DualSense 与 USB 服务测试。脚本输出到指定的独立目录并保留打补丁后的源码，不修改 BT-Haptics 发布资源。本次 Go 1.26.12 的两次独立输出目录构建，两组测试均通过。

使用 `python Verify-Pe.py <旧的签名 DLL> <旧的重建 DLL>` 复核旧签名 DLL 与 Go 1.26.5 重建文件的 PE 内容一致性（历史对照）。Go 1.26.12 的新构建是不同工具链产物，不参与该等价校验。
