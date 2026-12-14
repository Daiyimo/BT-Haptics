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
    private bool dsLoopback;
    private bool dsLoopbackClosed;
    private long dsLoopbackStopAt;
    private long dsLoopbackPulseAt;

    public async Task StartBridgeLoopbackAsync(string executable)
    {
        // Set only by the desktop launch flag, never by an HTTP request.
        var tool = ValidateBridgeLoopbackPath(executable);
        await operation.WaitAsync();
        try
        {
            Process? process = null;
            lock (gate)
            {
                if (shuttingDown || worker is not null)
                    throw new InvalidOperationException("请先停止当前会话，再启动桥接实验。");
                try
                {
                    dsInstance = new Mutex(false, @"Local\KunpengDS5.Control", out bool createdNew);
                    if (!createdNew) throw new InvalidOperationException("另一个 DualSense 桥接仍在运行。");
                    sessionId = Guid.NewGuid();
                    dsSession = dsLoopback = true;
                    dsLoopbackClosed = false;
                    dsLoopbackStopAt = 0;
                    dsLoopbackPulseAt = 0;
                    state = dsStage = "starting";
                    message = "正在启动仅软件桥接。不附加虚拟设备，不控制手柄。";
                    engine = "DualSense 桥接实验 · 软件回环";
                    dsAudioWarning = false;
                    padBound = false;
                    error = null;
                    ResetLevels();
                    StartLog("dualsense-loopback", "software");
                    string name = LoopbackContract.MapPrefix + Guid.NewGuid().ToString("N");
                    map = MemoryMappedFile.CreateNew(name, LoopbackContract.Size);
                    settings = map.CreateViewAccessor();
                    settings.Write(LoopbackContract.LeaseOffset, Environment.TickCount);
                    using var host = Process.GetCurrentProcess();
                    var start = new ProcessStartInfo(tool)
                    {
                        UseShellExecute = false, CreateNoWindow = true,
                        RedirectStandardOutput = true, RedirectStandardError = true,
                        StandardOutputEncoding = Encoding.UTF8, StandardErrorEncoding = Encoding.UTF8
                    };
                    start.ArgumentList.Add("--web-loopback-v1");
                    start.ArgumentList.Add(name);
                    start.ArgumentList.Add(host.Id.ToString(CultureInfo.InvariantCulture));
                    start.ArgumentList.Add(host.StartTime.ToFileTimeUtc().ToString(CultureInfo.InvariantCulture));
                    start.ArgumentList.Add(Path.Combine(Path.GetDirectoryName(tool)!, "libVIIPER.dll"));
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
                            WriteLog(args.Data);
                            if (args.Data == LoopbackContract.Closed)
                                dsLoopbackClosed = true;
                            else if (args.Data == LoopbackContract.Ready && !stopping)
                            {
                                dsLoopbackPulseAt = Stopwatch.GetTimestamp();
                                running = true;
                                state = "running";
                                dsStage = "loopback-ready";
                                message = "软件回环已就绪。未连接虚拟或实体手柄。";
                            }
                        }
                    };
                    if (!process.Start()) throw new IOException("无法启动桥接实验进程。");
                    process.BeginOutputReadLine();
                    _ = MonitorBridgeLoopbackAsync(process);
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

    public static string ValidateBridgeLoopbackPath(string path)
    {
        if (!Path.IsPathFullyQualified(path)
            || !string.Equals(Path.GetFileName(path), "KunpengBridge.Preview.exe", StringComparison.OrdinalIgnoreCase)
            || !File.Exists(path) || !File.Exists(Path.Combine(Path.GetDirectoryName(path)!, "libVIIPER.dll")))
            throw new ArgumentException("实验桥接需要指定 KunpengBridge.Preview.exe 的绝对路径，并在同目录放置 libVIIPER.dll。");
        return Path.GetFullPath(path);
    }

    private async Task MonitorBridgeLoopbackAsync(Process process)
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
                    expired = dsLoopbackStopAt != 0 && Stopwatch.GetElapsedTime(dsLoopbackStopAt).TotalSeconds >= 5
                        ? "桥接实验退出超时；无法确认软件清理。"
                        : !stopping && !running && Stopwatch.GetElapsedTime(started).TotalSeconds >= 10
                            ? "桥接实验启动超时。"
                            : !stopping && running && Stopwatch.GetElapsedTime(dsLoopbackPulseAt).TotalSeconds >= 2
                                ? "桥接工作进程心跳中断；无法确认软件清理。" : null;
                    if (expired is null && !stopping)
                        settings!.Write(LoopbackContract.LeaseOffset, Environment.TickCount);
                }
                if (expired is null) continue;
                monitorError = expired;
                try { if (!process.HasExited) process.Kill(); }
                catch (InvalidOperationException) when (process.HasExited) { }
                break;
            }
            await exit.WaitAsync(TimeSpan.FromSeconds(3));
            stderr = (await errors.WaitAsync(TimeSpan.FromSeconds(1))).Trim();
            clean = process.ExitCode == 0 && monitorError is null;
        }
        catch (Exception ex) { monitorError ??= ex.Message; }
        finally
        {
            lock (gate)
            {
                if (ReferenceEquals(worker, process))
                {
                    bool stopped = clean && dsLoopbackClosed && stopping;
                    WriteLog($"LOOPBACK_EXIT clean={clean} acknowledged={dsLoopbackClosed} {stderr}");
                    ReleaseSession();
                    engine = "DualSense 桥接实验 · 软件回环";
                    state = stopped ? "stopped" : "error";
                    dsStage = stopped ? "loopback-stopped" : "loopback-failed";
                    message = stopped ? "已确认软件回环退出。未操作任何手柄。"
                        : monitorError ?? (stderr.Length > 0 ? "桥接实验异常退出：" + stderr
                            : "桥接实验异常退出；未确认软件清理。");
                }
            }
        }
    }
}
