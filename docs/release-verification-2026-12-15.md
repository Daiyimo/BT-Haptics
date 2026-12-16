# 发布验证记录（2026-12-15，clean.1）

> 本文记录 RC.2 的历史结果。RC.3 的打包清单已包含 THIRD_PARTY_NOTICES.md，核验步骤见 [发布流程](release.md)。

本次验证在清理旧二进制历史之后、当前 codex/open-bridge 树上执行。全部为软件侧验证，不等同于真机/驱动验收。

## 发布产物

- `tools/publish.ps1 -Version 1.3.0-rc.2-clean.1 -RuntimeVersion 8.0.34` 完整成功：生成 player、source ZIP、审计与 SHA256SUMS。
- 玩家 ZIP SHA-256：`5fcd4cd98904517d4bc404672e06be51434ea8e3ed7de1a5cfbf23b64b6e050b`。
- 源码 ZIP SHA-256：`15bd4f8cbeaa22d2d055add982fea0aa09a91916f2c8c9d9772ad86188259d5f`。
- `public_release.py audit`：outer bundle 586 entries、Core.dll 1 resources、BT-Haptics.dll 19 resources。
- SHA256SUMS 逐文件重算一致；player ZIP 无旧运行组件名、无 KunpengBridge 预览；source ZIP 无 exe/dll/onnx。

## 测试结果

- Rust：23 tests 通过；`cargo fmt --check`、`cargo clippy --locked -- -D warnings` 通过。
- .NET：默认 53 通过（Core 33 + Web 20）；`EnableBridgeLab=true` 也 53 通过。
- Node 9、Python source-pack 2 通过。
- `tools/test-public-release.ps1` PASS（clean.1、设备枚举、Rust probe；桥接/驱动入口保持关闭）。
- `--self-test`、`--test-output` 通过；`tools/test-bridge-output.ps1` 跑 dry-run（本次 630 帧 / 3002 ms），request-ack 分位、挂起 worker 超时与终止路径 PASS。
- 源码 ZIP 解压到无 .git 临时目录：`SOURCE-MANIFEST.txt` 存在，1166 个 ZIP entries 无旧二进制；`tests/test_source_pack.py` 通过（无 .git 回退）。

## 桥接候选 v8（当前树）

- `tools/package-bridge-web-lab.ps1 -ViiperDll artifacts/bridge-web-lab-v7/libVIIPER.dll -OutputName bridge-web-lab-v8` 成功。
- 打包过程的 `--self-test`、`--test-output` 通过；`SHA256SUMS` 核对 0 mismatch。
- `tools/test-ds-loopback.ps1 -Candidate artifacts/bridge-web-lab-v8 -TestWorkerStall` 全 PASS：stop ID 400/400/409、worker stall 后 watchdog/clean restart、启停重启与 origin/marker/stale session、过期心跳与父进程丢失。

## 不在本次验证范围内

- 真机 USB/接收器、HidHide 隔离、实体 HID 写入延迟、体感轴序/比例与游戏兼容性未验收，仍需要硬件与驱动程序。
- RC.2 的源码 ZIP 只包含 `docs/public-release.md`（不是测试/历史文档），且当时 `THIRD_PARTY_NOTICES.md` 不在 source_files 清单中；RC.3 起已修正，当前打包清单包含许可证、第三方声明和变更日志。
- 完整浏览器 E2E 未在本轮重新运行；Node 纯逻辑测试通过。
