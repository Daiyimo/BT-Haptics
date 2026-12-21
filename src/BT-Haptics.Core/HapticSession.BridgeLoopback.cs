// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Diagnostics;
using System.Globalization;
using System.IO.MemoryMappedFiles;
using System.Text;
using BTHaptics.BridgeProtocol;

namespace KP70Studio.Core;

public sealed partial class HapticSession
{
    private bool dsIsolation;
    private bool dsLoopback;
    private bool dsLoopbackClosed;
    private long dsLoopbackStopAt;
    private long dsLoopbackPulseAt;

    internal async Task StartBridgeLabAsync(string executable, DeviceInfo? selected, string? expectedTag, bool isolated, bool cyclePort = false)
    {
        if (!EngineResources.BridgeLabEnabled) throw new InvalidOperationException("未启用桥接实验。");
        bool software = selected is null;
        string label = software ? "DualSense 桥接实验 · 软件回环" : "DualSense 桥接";
        // Set by the desktop launcher or its embedded payload, never by an HTTP request.
        var tool = ValidateBridgeLoopbackPath(executable);
        await operation.WaitAsync();
        try
        {
            var saved = selected is null ? null : profiles.LoadDualSense(selected);
            var client = software ? null : DriverTools.Usbip();
            Process? process = null;
            lock (gate)
            {
                if (shuttingDown || worker is not null)
                    throw new InvalidOperationException("请先停止当前会话，再启动桥接实验。");
                if (saved is not null && ProfileStore.GetETag(saved) != expectedTag)
                    throw new ConfigurationConflictException();
                try
                {
                    dsInstance = new Mutex(false, @"Local\KunpengDS5.Control", out bool createdNew);
                    if (!createdNew) throw new InvalidOperationException("另一个 DualSense 桥接仍在运行。");
                    sessionId = Guid.NewGuid();
                    dsSession = true;
                    dsIsolation = !software && isolated;
                    dsLoopback = software;
                    device = selected;
                    dsLoopbackClosed = false;
                    dsLoopbackStopAt = 0;
                    dsLoopbackPulseAt = 0;
                    state = dsStage = "starting";
                    message = software ? "正在启动软件回环。不附加虚拟设备，不控制手柄。"
                        : isolated ? "正在核对实体手柄并准备临时隔离…" : "正在创建虚拟 DualSense，实体手柄仍可见。";
                    engine = label;
                    dsAudioWarning = false;
                    padBound = false;
                    error = null;
                    ResetLevels();
                    StartLog("dualsense-lab", selected?.Pid ?? "software");
                    string name = (software ? LoopbackContract.MapPrefix : LoopbackContract.NativePrefix) + Guid.NewGuid().ToString("N");
                    map = MemoryMappedFile.CreateNew(name, LoopbackContract.Size);
                    settings = map.CreateViewAccessor();
                    settings.Write(LoopbackContract.LeaseOffset, Environment.TickCount);
                    if (selected is not null)
                    {
                        ApplyDualSense(selected.Pid, saved!);
                    }
                    using var host = Process.GetCurrentProcess();
                    var start = new ProcessStartInfo(tool)
                    {
                        UseShellExecute = false, CreateNoWindow = true,
                        RedirectStandardOutput = true, RedirectStandardError = true,
                        StandardOutputEncoding = Encoding.UTF8, StandardErrorEncoding = Encoding.UTF8
                    };
                    // VIIPER falls back to usbip.exe after a native attach failure.
                    // Prefer the installed win2 client, even if the tray predates the installation.
                    if (client is not null)
                        start.Environment["PATH"] = Path.GetDirectoryName(client) + ";" + start.Environment["PATH"];
                    start.ArgumentList.Add(software ? "--web-loopback-v1" : "--web-native-v1");
                    start.ArgumentList.Add(name);
                    start.ArgumentList.Add(host.Id.ToString(CultureInfo.InvariantCulture));
                    start.ArgumentList.Add(host.StartTime.ToFileTimeUtc().ToString(CultureInfo.InvariantCulture));
                    start.ArgumentList.Add(Path.Combine(Path.GetDirectoryName(tool)!, "libVIIPER.dll"));
                    if (software) start.ArgumentList.Add(resources.RustEnginePath);
                    if (selected is not null)
                    {
                        start.ArgumentList.Add(selected.Pid);
                        start.ArgumentList.Add(selected.Path);
                        start.ArgumentList.Add(resources.RustEnginePath);
                        if (isolated) start.ArgumentList.Add(cyclePort ? "--isolate-cycle" : "--isolate");
                        if (saved!.Sticks is { Enabled: true } sticks)
                        {
                            start.ArgumentList.Add("--sticks");
                            start.ArgumentList.Add(System.Text.Json.JsonSerializer.Serialize(sticks));
                        }
                    }
                    process = new Process { StartInfo = start };
                    worker = process;
                    process.OutputDataReceived += (_, args) =>
                    {
                        if (args.Data is null) return;
                        lock (gate)
                        {
                            if (!ReferenceEquals(worker, process)) return;
                            if (args.Data == LoopbackContract.Pulse)
                            {
                                if (running && !stopping) dsLoopbackPulseAt = Stopwatch.GetTimestamp();
                                return;
                            }
                            if (!software && args.Data.StartsWith("BRIDGE_LEVELS ", StringComparison.Ordinal))
                            {
                                if (running && !stopping) ReadBridgeLevels(args.Data);
                                return;
                            }
                            WriteLog(args.Data);
                            if (args.Data == "BTH_DS_ATTACH_RETRY" && !running && !stopping)
                                message = "正在重新连接 USB/IP 虚拟控制器…";
                            if (!software && running && ParseVirtualReportRate(args.Data) is double hz)
                            {
                                virtualReportRateHz = hz;
                                virtualRateReceivedAt = Stopwatch.GetTimestamp();
                            }
                            if (args.Data == LoopbackContract.Closed)
                                dsLoopbackClosed = true;
                            else if (args.Data == LoopbackContract.Ready && !stopping)
                            {
                                dsLoopbackPulseAt = Stopwatch.GetTimestamp();
                                running = true;
                                state = "running";
                                padBound = !software;
                                dsStage = software ? "loopback-ready" : "native-ready";
                                message = software ? "软件回环已就绪。未连接虚拟或实体手柄。"
                                    : isolated ? "实体手柄已隔离。现在可打开 Steam，建议在游戏属性中禁用 Steam 输入。" : "原生输出已就绪。实体手柄仍可见，游戏可能收到重复输入。";
                            }
                        }
                    };
                    if (!process.Start()) throw new IOException("无法启动桥接实验进程。");
                    process.BeginOutputReadLine();
                    _ = MonitorBridgeLabAsync(process, software, label, isolated);
                }
                catch (Exception ex)
                {
                    // If Start succeeded but pipe setup failed, the worker's lease stops it.
                    ReleaseSession();
                    process?.Dispose();
                    state = "error";
                    dsStage = "start-failed";
                    message = ex.Message;
                    throw;
                }
            }
        }
        finally { operation.Release(); }
    }

    private void ReadBridgeLevels(string line)
    {
        var fields = line.Split(' ');
        if (fields.Length != 9 || fields[8] is not ("0" or "1")) return;
        Span<int> values = stackalloc int[7];
        for (int i = 0; i < values.Length; i++)
        {
            int max = i < 4 ? 255 : i < 6 ? 80 : 1;
            if (!int.TryParse(fields[i+1], out int value) || value < 0 || value > max) return;
            values[i] = (value * 100 + max / 2) / max;
        }
        shoulderLeft = values[0]; shoulderRight = values[1];
        gripLeft = values[2]; gripRight = values[3];
        triggerLeft = values[4]; triggerRight = values[5];
        string force = !dualSense.TriggerEffects ? "扳机力反馈已关闭"
            : fields[8] == "0" ? "等待游戏发送扳机指令" : "已收到游戏扳机指令";
        triggerState = force + " · " + (!dualSense.MotionEnabled ? "体感关闭" : values[6] > 0 ? "收到体感帧" : "等待体感帧");
    }

    public static string ValidateBridgeLoopbackPath(string path)
    {
        if (!Path.IsPathFullyQualified(path)
            || !string.Equals(Path.GetFileName(path), "KunpengBridge.Preview.exe", StringComparison.OrdinalIgnoreCase)
            || !File.Exists(path) || !File.Exists(Path.Combine(Path.GetDirectoryName(path)!, "libVIIPER.dll")))
            throw new ArgumentException("实验桥接需要指定 KunpengBridge.Preview.exe 的绝对路径，并在同目录放置 libVIIPER.dll。");
        return Path.GetFullPath(path);
    }

    internal static async Task WaitForExitAfterKillAsync(Task exit, TimeSpan grace, Action onUnconfirmed,
        Action? terminate = null)
    {
        // A rejected kill request does not prove the worker has exited.
        // Keep the same monitor and the session lock until exit is confirmed.
        try { terminate?.Invoke(); }
        catch (Exception ex) when (ex is System.ComponentModel.Win32Exception or InvalidOperationException or NotSupportedException)
        {
            if (!exit.IsCompleted) onUnconfirmed();
            await exit;
            return;
        }
        try { await exit.WaitAsync(grace); }
        catch (TimeoutException)
        {
            onUnconfirmed();
            // Do not release the session lock until the killed worker is confirmed gone.
            await exit;
        }
    }

    private async Task MonitorBridgeLabAsync(Process process, bool software, string label, bool isolated)
    {
        // Avoid process waits while the caller holds the session lock.
        await Task.Yield();
        string? monitorError = null;
        string stderr = "";
        bool clean = false;
        try
        {
            Task<string> errors = process.StandardError.ReadToEndAsync();
            Task exit = process.WaitForExitAsync(); // Also drains the async stdout reader.
            long started = Stopwatch.GetTimestamp();
            while (await Task.WhenAny(exit, Task.Delay(100)) != exit)
            {
                string? expired;
                lock (gate)
                {
                    if (!ReferenceEquals(worker, process)) return;
                    expired = dsLoopbackStopAt != 0 && Stopwatch.GetElapsedTime(dsLoopbackStopAt).TotalSeconds >= (isolated ? 45 : 5)
                        ? "桥接实验退出超时；无法确认桥接清理。"
                        : !stopping && !running && Stopwatch.GetElapsedTime(started).TotalSeconds >= (isolated ? 45 : 16)
                            ? "虚拟手柄启动超时。请检查 USB/IP 控制器并关闭其他占用它的虚拟手柄程序。"
                            : !stopping && running && Stopwatch.GetElapsedTime(dsLoopbackPulseAt).TotalSeconds >= 2
                                ? "桥接工作进程心跳中断；无法确认桥接清理。" : null;
                    if (expired is null && !stopping)
                        settings!.Write(LoopbackContract.LeaseOffset, Environment.TickCount);
                }
                if (expired is null) continue;
                monitorError = expired;
                break;
            }
            await WaitForExitAfterKillAsync(exit, TimeSpan.FromSeconds(3), () =>
            {
                lock (gate)
                {
                    if (ReferenceEquals(worker, process))
                    {
                        state = "error";
                        running = false;
                        stopping = true;
                        dsStage = (software ? "loopback-" : "native-") + "failed";
                        message = monitorError + " 进程尚未退出，请重试停止。";
                    }
                }
            }, monitorError is null ? null : process.Kill);
            stderr = (await errors.WaitAsync(TimeSpan.FromSeconds(1))).Trim();
            clean = process.ExitCode == 0 && monitorError is null;
        }
        catch (Exception ex) { monitorError ??= ex.Message; }
        finally
        {
            bool isolationPending = isolated && File.Exists(Path.Combine(AppPaths.ProfileDirectory, "isolation.json"));
            lock (gate)
            {
                if (ReferenceEquals(worker, process))
                {
                    bool stopped = clean && dsLoopbackClosed && stopping && !isolationPending;
                    WriteLog($"LOOPBACK_EXIT clean={clean} acknowledged={dsLoopbackClosed} {stderr}");
                    ReleaseSession();
                    engine = label;
                    state = stopped ? "stopped" : "error";
                    dsStage = (software ? "loopback-" : "native-") + (stopped ? "stopped" : "failed");
                    message = stopped ? (software ? "已确认软件回环退出。未操作任何手柄。" : "桥接已关闭，输出进程已确认清零。")
                        : monitorError ?? (stderr.Length > 0 ? "DS 兼容失败 · " + stderr
                            : "桥接实验异常退出，未确认桥接清理。");
                    if (!stopped && isolationPending)
                        message += " 隔离恢复尚未确认，请关闭 HidHide 配置窗口，从托盘退出并重新打开完整版以恢复实体手柄。";
                }
            }
        }
    }
}
