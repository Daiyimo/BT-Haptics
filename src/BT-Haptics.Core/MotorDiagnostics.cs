// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Diagnostics;
using System.Globalization;

namespace KP70Studio.Core;

internal static class MotorDiagnostics
{
    internal static readonly string[] Names = ["左肩键", "右肩键", "左握把", "右握把", "左扳机", "右扳机"];

    internal static async Task RunAsync(EngineResources resources, DeviceInfo device, int channel)
    {
        if (!device.NativeRhythm) throw new InvalidOperationException("当前型号尚未验证六通道静音直驱测试。");
        if (channel is < 0 or >= 6) throw new ArgumentOutOfRangeException(nameof(channel));
        if (device.Access != "ready" || device.SessionAttached)
            throw new InvalidOperationException("控制接口尚未就绪，请重新检测手柄后再测试。");
        if (channel < 2 && !device.Shoulders || channel is 2 or 3 && !device.Input)
            throw new InvalidOperationException($"当前设备的{Names[channel]}通道不可用，请重新检测手柄。");
        ProcessStartInfo start = new(resources.RustEnginePath) {
            UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true
        };
        foreach (string argument in new[] { "--motor-test", device.Path, device.Pid, channel.ToString(CultureInfo.InvariantCulture) })
            start.ArgumentList.Add(argument);
        using Process worker = Process.Start(start) ?? throw new IOException("无法启动静音马达测试。");
        Task<string> output = worker.StandardOutput.ReadToEndAsync();
        Task<string> error = worker.StandardError.ReadToEndAsync();
        using CancellationTokenSource timeout = new(TimeSpan.FromSeconds(5));
        try { await worker.WaitForExitAsync(timeout.Token); }
        catch (OperationCanceledException) {
            worker.Kill(entireProcessTree: true);
            throw new IOException("马达测试超时，请重新连接手柄后重试。");
        }
        string result = await output;
        if (result.Contains("NATIVE_HID_CLEAR_UNCONFIRMED ", StringComparison.Ordinal))
            throw new IOException("测试结束时未确认手柄停止震动和释放扳机，请重新连接手柄。");
        if (worker.ExitCode != 0 || !result.Contains("MOTOR_TEST_COMPLETE", StringComparison.Ordinal))
            throw new IOException("静音马达测试未完成。请检查手柄连接并退出北通智控。" + (await error).Trim());
    }
}
