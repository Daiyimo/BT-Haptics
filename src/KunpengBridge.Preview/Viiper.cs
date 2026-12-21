// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Diagnostics;

// The engine owns the Go runtime, USB/IP listener and every VIIPER handle.
// Keep the managed process responsible for device selection and recovery only.
internal sealed class Viiper(string path, string? engine = null)
{
    private Process? worker;
    private Stream? input, output;
    private bool startupRejected;
    public Feedback Feedback { get; } = new();

    private Process Launch(string mode)
    {
        string executable = engine ?? Path.Combine(AppContext.BaseDirectory, "bt-haptics-engine.exe");
        if (!Path.IsPathFullyQualified(executable) || !File.Exists(executable))
            throw new FileNotFoundException("Missing Rust engine. Specify --engine <absolute path>.", executable);
        var info = new ProcessStartInfo(executable)
        {
            UseShellExecute = false, CreateNoWindow = true,
            RedirectStandardInput = true, RedirectStandardOutput = true
        };
        info.ArgumentList.Add("--ds-usb-v1");
        info.ArgumentList.Add(Path.GetFullPath(path));
        info.ArgumentList.Add(mode);
        return Process.Start(info) ?? throw new IOException("Cannot start USB/IP engine.");
    }

    public void Probe()
    {
        using var probe = Launch("--probe");
        Wait(probe);
        Console.Write(probe.StandardOutput.ReadToEnd());
    }

    private static void Wait(Process child, bool startupRejected = false)
    {
        if (!child.WaitForExit(5000))
        {
            child.Kill();
            child.WaitForExit(2000);
            throw new IOException("USB/IP engine shutdown timeout. Check virtual device state.");
        }
        if (child.ExitCode != 0 && !(startupRejected && child.ExitCode == 1)) throw new IOException("USB/IP engine failed or cleanup was not confirmed.");
    }

    private static string Explain(int error) => error switch
    {
        6 => "USB/IP 拒绝了挂接请求。请检查账户访问虚拟控制器的权限及安全软件拦截记录。",
        5 => "USB/IP 控制器被占用。请先关闭其他虚拟手柄程序，等待几秒后重试。",
        4 => "USB/IP 直接挂接失败，且找不到备用工具 usbip.exe。请修复安装 usbip-win2 完整版后重启托盘程序。",
        3 => "无法打开 USB/IP 控制器。请检查设备管理器中的虚拟主控制器是否启用，刚安装后请重启 Windows。",
        2 => "USB/IP 本机连接失败。请检查本机回环连接是否受限，关闭占用虚拟手柄的程序后重试。",
        1 => "USB/IP 控制器未接受挂接请求。请核对 usbip-win2 驱动与客户端版本，更新后重启 Windows。",
        _ => "VIIPER 无法创建或挂接虚拟手柄。请关闭其他虚拟手柄程序，确认只启用了一个 USB/IP 控制器，刚安装后请重启 Windows。"
    };

    private int ReadCode()
    {
        int code = output!.ReadByte();
        return code < 0 ? throw new EndOfStreamException("USB/IP engine disconnected.") : code;
    }

    public bool Start(bool autoAttach, Func<bool>? stillRequested = null)
    {
        startupRejected = false;
        worker = Launch(autoAttach ? "--attach" : "--loopback");
        input = worker.StandardInput.BaseStream;
        output = worker.StandardOutput.BaseStream;
        int code = ReadCode();
        if (code == 6 && autoAttach)
        {
            // Rust has already released the failed bus. Confirm that the Web
            // session still wants a device before the one permitted retry.
            if (stillRequested?.Invoke() == false) return false;
            Console.WriteLine("BTH_DS_ATTACH_RETRY");
            Thread.Sleep(450);
            if (stillRequested?.Invoke() == false) return false;
            input.WriteByte(1);
            input.Flush();
            code = ReadCode();
        }
        if (code == 0) return true;
        int issue = ReadCode();
        // A rejection frame is sent only after confirmed cleanup. Preserve its diagnostic.
        startupRejected = true;
        throw new IOException(code switch
        {
            1 => "无法启动本机 USB/IP 回环服务，请检查本机网络及安全软件拦截记录。",
            2 => "VIIPER 无法创建 USB 总线，请退出其他虚拟手柄程序后重试。",
            3 or 4 => Explain(issue),
            _ => "VIIPER could not enable its feedback callback."
        });
    }

    public void Send(ReadOnlySpan<byte> data)
    {
        if (data.Length != 33) throw new ArgumentException("ASB input requires exactly 33 bytes.");
        long sent = Stopwatch.GetTimestamp();
        input!.Write(data);
        input.Flush();
        Span<byte> packet = stackalloc byte[128];
        for (int count = 0; ; count++)
        {
            int length = ReadCode();
            if (length == 0) return;
            if (length is < 3 or > 128 || count >= 32) throw new InvalidDataException("Invalid ASB response.");
            output!.ReadExactly(packet[..length]);
            Feedback.Accept(packet[..length], sent);
        }
    }

    public void Stop()
    {
        if (worker is null) return;
        using var child = worker;
        worker = null;
        // EOF releases the USB device, including when the managed parent dies.
        try { child.StandardInput.Close(); }
        finally { Wait(child, startupRejected); }
    }
}
