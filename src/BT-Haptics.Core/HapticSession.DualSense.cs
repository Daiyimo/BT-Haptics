// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.ComponentModel;
using System.Diagnostics;
using System.Globalization;
using System.IO.MemoryMappedFiles;
using System.Text;

namespace KP70Studio.Core;

public sealed partial class HapticSession
{
    private Task StartDualSenseCore()
    {
        DeviceInfo selected;
        Process? process = null;
        try
        {
            lock (gate)
            {
                selected = device ?? throw new InvalidOperationException("未选择手柄。");
                dsInstance = new Mutex(false, "Local\\KunpengDS5.Control", out bool createdNew);
                if (!createdNew)
                {
                    dsInstance.Dispose();
                    dsInstance = null;
                    throw new InvalidOperationException("请先退出独立的鲲鹏 DualSense 程序。");
                }
                StartLog("dualsense", selected.Pid);
                string mapName = "Local\\AudioRumble-DS-" + Guid.NewGuid().ToString("N");
                map = MemoryMappedFile.CreateNew(mapName, 32);
                settings = map.CreateViewAccessor();
                settings.Write(20, selected.ForceTriggers ? 1 : 0);
                // Motion is independent of feedback; UpdateDualSense writes its established bridge flag.
                UpdateDualSense(selected.Pid, dualSense);
                state = "starting";
                message = "正在隔离实体手柄并创建虚拟 DualSense…";
                engine = "DualSense 桥接";
                CurrentDsMapName = mapName;
            }

            ProcessStartInfo start = new(resources.BridgePath)
            {
                UseShellExecute = false,
                CreateNoWindow = true,
                RedirectStandardOutput = true,
                RedirectStandardError = true,
                StandardOutputEncoding = Encoding.UTF8,
                StandardErrorEncoding = Encoding.UTF8
            };
            start.ArgumentList.Add(CurrentDsMapName);
            start.ArgumentList.Add(Environment.ProcessId.ToString());
            start.ArgumentList.Add(selected.Pid);
            start.ArgumentList.Add(selected.Path);
            start.ArgumentList.Add("--share-buttons");
            start.ArgumentList.Add("--motion-settings");
            process = new() { StartInfo = start, EnableRaisingEvents = true };
            lock (gate) worker = process;
            process.OutputDataReceived += (_, args) =>
            {
                if (args.Data is null) return;
                lock (gate)
                {
                    if (!ReferenceEquals(worker, process)) return;
                    WriteLog(args.Data);
                    if (args.Data == "USB_RESTORING")
                    {
                        running = false;
                        state = "restoring";
                        dsStage = "restoring";
                        message = "正在重新连接实体手柄…";
                    }
                    if (stopping || dsStage == "restoring") return;
                    if (ParseVirtualReportRate(args.Data) is double hz)
                    {
                        virtualReportRateHz = hz;
                        virtualRateReceivedAt = Stopwatch.GetTimestamp();
                    }
                    if (args.Data == "ISOLATING")
                    {
                        state = "starting";
                        message = "正在隔离实体手柄…";
                        dsStage = "isolating";
                    }
                    if (args.Data.StartsWith("READY ", StringComparison.Ordinal))
                    {
                        running = true;
                        state = "running";
                        message = "";
                        dsStage = "bridge-ready";
                    }
                    if (args.Data.StartsWith("AUDIO_WARNING ", StringComparison.Ordinal))
                    {
                        dsAudioWarning = true;
                        message = "桥接报告音频异常，请检查 Windows 默认播放设备。";
                    }
                }
            };
            process.Start();
            process.BeginOutputReadLine();
            _ = MonitorDualSenseExit(process);
            return Task.CompletedTask;
        }
        catch (Exception ex)
        {
            string failure = ex.Message;
            lock (gate)
            {
                WriteLog(failure);
                ReleaseSession();
                error = failure;
                state = "error";
                message = failure;
                dsStage = "start-failed";
            }
            process?.Dispose();
            throw;
        }
    }

    private async Task MonitorDualSenseExit(Process process)
    {
        try
        {
            string errorText = (await process.StandardError.ReadToEndAsync()).Trim();
            await process.WaitForExitAsync();
            bool clean = process.ExitCode == 0;
            lock (gate)
            {
                WriteLog($"EXIT {process.ExitCode} {errorText}");
                if (!ReferenceEquals(worker, process)) return;
                running = false;
                bool restoreReported = dsStage == "restoring";
                var outcome = ClassifyDualSenseExit(clean, restoreReported, errorText);
                ReleaseSession();
                state = outcome.State;
                message = outcome.Message;
                dsStage = outcome.Stage;
            }
        }
        finally
        {
            process.Dispose();
        }
    }

    private string CurrentDsMapName { get; set; } = "";

    internal static double? ParseVirtualReportRate(string line)
    {
        if (!line.StartsWith("INPUT_RATE ", StringComparison.Ordinal)) return null;
        long elapsed = 0;
        long writes = -1;
        foreach (string field in line.Split(' ', StringSplitOptions.RemoveEmptyEntries).Skip(1))
        {
            string[] pair = field.Split('=', 2);
            if (pair.Length != 2) continue;
            if (pair[0] == "elapsed_ms" && long.TryParse(pair[1], NumberStyles.Integer, CultureInfo.InvariantCulture, out long ms)) elapsed = ms;
            if (pair[0] == "ds_writes" && long.TryParse(pair[1], NumberStyles.Integer, CultureInfo.InvariantCulture, out long count)) writes = count;
        }
        return elapsed > 0 && writes >= 0 ? writes * 1000.0 / elapsed : null;
    }

    internal static (string State, string Stage, string Message) ClassifyDualSenseExit(
        bool clean, bool restoreReported, string error)
    {
        if (!clean || error.Contains("HIDHIDE_RESTORE", StringComparison.Ordinal)
            || error.Contains("USB_RESTORE ", StringComparison.Ordinal))
            return ("error", "restore-unconfirmed", ExplainDualSenseError(error));
        return restoreReported
            ? ("stopped", "bridge-stopped", "桥接已退出。请确认实体手柄重新出现并能响应按键。")
            : ("error", "restore-unconfirmed", "桥接提前退出，未确认实体手柄恢复。请检查设备是否重新出现。");
    }

    private static string ExplainDualSenseError(string error)
    {
        if (error.Contains("HIDHIDE_RESTORE", StringComparison.Ordinal))
            return "未能解除实体手柄的隐藏。请在 HidHide 中检查隐藏设置。\n" + error;
        if (error.Contains("USB_RESTORE ", StringComparison.Ordinal))
            return "已解除隐藏，但实体手柄重新连接失败。请重新插拔。\n" + error;
        if (error.Contains("USB_RECONNECT 1223", StringComparison.Ordinal))
            return "已取消连接。启动兼容需要允许 Windows 授权。";
        return error switch
        {
            "USB_RECONNECT 3010" => "Windows 需要重启才能恢复手柄输入。",
            "USB_RECONNECT 1167" => "USB 重连后未找到手柄。",
            "USB_RECONNECT 1460" => "Windows 手柄重连超时，兼容已停止。",
            "HIDHIDE_MISSING" => "缺少原手柄隐藏驱动。请先安装 HidHide。",
            "The previous DualSense session is still stopping." => "上一轮兼容仍在退出，请稍后重试。",
            _ when error.Contains("USB_RECONNECT ", StringComparison.Ordinal) => "原手柄重新连接失败。\n" + error,
            _ when error.StartsWith("A USB/IP virtual DualSense", StringComparison.Ordinal) =>
                "系统里已有 USB/IP 虚拟 DualSense。请退出旧桥接后重试。",
            _ when error.StartsWith("No supported Kunpeng", StringComparison.Ordinal) =>
                "未找到可用的鲲鹏 70 控制接口。",
            _ when error.Contains("virtual USB bus", StringComparison.Ordinal)
                || error.Contains("usbip-win2", StringComparison.Ordinal) =>
                "虚拟 USB 手柄创建失败。请确认 usbip-win2 UDE 驱动已启用。\n" + error,
            _ when string.IsNullOrWhiteSpace(error) => "DualSense 桥接异常退出，无法确认实体手柄已恢复。",
            _ => error
        };
    }
}
