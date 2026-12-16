# Git 历史旧二进制清理记录（2026-12-15）

## 结果摘要

- 2026-12-15 从 `main`、`release/1.3.0-rc.2-public`、`codex/open-bridge` 的全部历史中移除了 `src/BT-Haptics.Core/Native/` 下的 7 个旧运行文件，并清理了本地对象库。
- 三个分支在 `--force-with-lease` 保护下推送至 origin（无 tag；查询时 GitHub Releases 为 0）。
- 原权利人的授权与旧 EXE 的源码归属**仍未证明**。这次清理只是移除本仓库的历史副本，不等于取得许可，也不等于补出了对应源码。

## 移除的文件

`HidHideSetup.exe`、`KP70HapticsEngine.exe`、`KunpengBridge.exe`、`UsbIpSetup.exe`、`libVIIPER.dll`、`onnxruntime.dll`、`silero_vad.onnx`。哈希与来源见[二进制库存](binary-inventory.md)。

## 重写前后基线

| 分支 | 清理前 | 清理后 |
|---|---|---|
| `main` | `ec95e4d` | `0531b40` |
| `release/1.3.0-rc.2-public` | `a25f683` | `92faf5d` |
| `codex/open-bridge` | `5312753` | `c00af1b` |

`codex/open-bridge` 的旧 HEAD 树与新 HEAD 树相同（它此前已经不在索引中保留二进制）；`main` 与 release 的新旧树只差这 7 个文件的删除。

## 做法与备份

1. 重写前创建了未跟踪的本地备份：`.tools/history-cleanup-20261215-002246/all-refs-before-cleanup.bundle`（`git bundle verify` 通过）及 `refs-before.txt`、`rewrite-map.txt`。备份不随仓库发布。
2. 用 `git filter-branch --index-filter` 在 `--all` 上 `git rm --cached --ignore-unmatch` 掉上述 7 条路径（保留原提交拓扑）。
3. 删除 `refs/original`，执行 `git reflog expire --expire=now --all` 与 `git gc --prune=now`。
4. 用明确的旧 SHA 作为 lease，对三个分支逐一 `git push --force-with-lease`，`git ls-remote origin` 已确认远端一致。

## 验证

- `git rev-list --all --objects` 不再包含旧文件名。
- 7 个旧 blob 的 `git cat-file -e` 全部失败（对象已不可达并清除）。
- 新旧 `main`/release 树的 diff 只有 7 个二进制删除；`codex/open-bridge` 新旧树完全相同。
- 无 tag；清理前 `git ls-remote origin` 仅三个分支。

## 仍未解决 / 不保证清理的范围

- **授权与源码归属仍未证明**：不能据此声称旧二进制已经取得许可；不得在未取得许可前重新引入。
- 仓库外已经下载、转发或打包的旧副本无法由本仓库撤回；第三方镜像、GitHub 服务端缓存/不可达对象何时真正被回收也不在本仓库控制范围内。
- 本地备份 bundle 含旧对象，仅用于恢复，未提交、未上传；如不再需要，应由维护者决定是否删除。
