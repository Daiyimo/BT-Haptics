// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Diagnostics;
using System.Runtime.InteropServices;

// Native ABI pinned to the asb14 build shipped in third_party/libviiper.
// Keep the Go runtime loaded until process exit; removing USB resources is separate.
internal sealed class Viiper
{
    [StructLayout(LayoutKind.Sequential)]
    private struct Config
    {
        public nint Address;
        public ulong ConnectionTimeoutMs, DeviceConnectTimeoutMs;
        public uint WriteFlushMs;
    }

    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    private delegate void LogFn(int level, nint utf8);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    private delegate uint VersionFn();
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    private delegate byte NewServerFn(in Config options, out nuint server, nint log);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    private delegate byte CreateBusFn(nuint server, out uint bus);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    private delegate byte CreateDeviceFn(nuint server, out nuint controller, uint bus, byte attach, ushort vendor, ushort product, nint opts);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    private unsafe delegate byte InputFn(nuint device, byte* input, uint count);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    private delegate byte SetCallbackFn(nuint device, nint callback, nuint context);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    private unsafe delegate void FeedbackFn(nuint context, byte* buffer, uint count);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    private delegate byte CloseFn(nuint handle);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    private delegate byte RemoveBusFn(nuint server, uint bus);
    // libVIIPER installs its logger process-wide. Root the callback for the
    // lifetime of this one-server worker. Never forward USB paths or raw logs.
    private static readonly LogFn Logger = OnLog;
    private static volatile AttachIssue issue;
    private static void OnLog(int level, nint utf8)
    {
        if (level < 4 || utf8 == 0) return;
        try
        {
            var detected = Classify(Marshal.PtrToStringUTF8(utf8) ?? "");
            if (detected > issue) issue = detected;
        }
        catch (Exception) { /* No exception may escape into the native runtime. */ }
    }

    private enum AttachIssue { Unknown, Protocol, Network, Controller, MissingClient, Busy, Denied }

    private static AttachIssue Classify(string text)
    {
        string s = text.ToLowerInvariant();
        if (s.Contains("access is denied") || s.Contains("permission denied") || s.Contains("拒绝访问")
            || s.Contains("elevation") || s.Contains("需要提升")) return AttachIssue.Denied;
        if (s.Contains("used by another process") || s.Contains("sharing violation") || s.Contains("device is busy")
            || s.Contains("另一个程序") || s.Contains("设备忙")) return AttachIssue.Busy;
        if (s.Contains("usbip.exe was not found")) return AttachIssue.MissingClient;
        if (s.Contains("discovery:") || s.Contains("failed to open usbip-win2")) return AttachIssue.Controller;
        if (s.Contains("connection refused") || s.Contains("timed out") || s.Contains("超时") ||
            s.Contains("actively refused")) return AttachIssue.Network;
        if (s.Contains("deviceiocontrol") || s.Contains("invalid usb port")) return AttachIssue.Protocol;
        return AttachIssue.Unknown;
    }

    private static string Explain(AttachIssue error) => error switch
    {
        AttachIssue.Denied => "USB/IP 拒绝了挂接请求。请检查账户访问虚拟控制器的权限及安全软件拦截记录。",
        AttachIssue.Busy => "USB/IP 控制器被占用。请先关闭其他虚拟手柄程序，等待几秒后重试。",
        AttachIssue.MissingClient => "USB/IP 直接挂接失败，且找不到备用工具 usbip.exe。请修复安装 usbip-win2 完整版后重启托盘程序。",
        AttachIssue.Controller => "无法打开 USB/IP 控制器。请检查设备管理器中的虚拟主控制器是否启用，刚安装后请重启 Windows。",
        AttachIssue.Network => "USB/IP 本机连接失败。请检查本机回环连接是否受限，关闭占用虚拟手柄的程序后重试。",
        AttachIssue.Protocol => "USB/IP 控制器未接受挂接请求。请核对 usbip-win2 驱动与客户端版本，更新后重启 Windows。",
        _ => "VIIPER 无法创建或挂接虚拟手柄。请关闭其他虚拟手柄程序，确认只启用了一个 USB/IP 控制器，刚安装后请重启 Windows。"
    };

    private sealed class AttachFailure(AttachIssue error) : IOException(Explain(error))
    {
        public bool Retryable => error is not (AttachIssue.Denied or AttachIssue.MissingClient);
    }

    private readonly NewServerFn startup;
    private readonly CreateBusFn createBus;
    private readonly CreateDeviceFn createDevice;
    private readonly InputFn input;
    private readonly SetCallbackFn setCallback;
    private readonly FeedbackFn callback;
    private readonly CloseFn removeDevice, closeServer;
    private readonly RemoveBusFn removeBus;
    private nuint server, device;
    private uint bus;
    private int feedbackActive;
    public uint Version { get; }
    public Feedback Feedback { get; } = new();
    public unsafe Viiper(string path)
    {
        nint handle = NativeLibrary.Load(Path.GetFullPath(path), typeof(Viiper).Assembly,
            DllImportSearchPath.UseDllDirectoryForDependencies | DllImportSearchPath.System32);
        T Load<T>(string name) where T : Delegate => Marshal.GetDelegateForFunctionPointer<T>(NativeLibrary.GetExport(handle, name));
        Version = Load<VersionFn>("GetVIIPERASBPatchVersion")();
        if (Version != 14) throw new NotSupportedException($"ASB ABI 14 required, found {Version}.");
        startup = Load<NewServerFn>("NewUSBServerASBLoopback");
        createBus = Load<CreateBusFn>("CreateUSBBus");
        createDevice = Load<CreateDeviceFn>("CreateDualSenseDevice");
        input = Load<InputFn>("SetDualSenseASBInputState");
        setCallback = Load<SetCallbackFn>("SetDualSenseASBRawOutputCallback");
        removeDevice = Load<CloseFn>("RemoveDualSenseDevice");
        removeBus = Load<RemoveBusFn>("RemoveUSBBus");
        closeServer = Load<CloseFn>("CloseUSBServer");
        callback = Receive;
    }
    public bool Start(bool autoAttach, Func<bool>? stillRequested = null)
    {
        if (!autoAttach) { StartOnce(false, ":0"); return true; }
        return AttachWithRetry(endpoint => StartOnce(true, endpoint), Stop, stillRequested);
    }

    private static bool AttachWithRetry(Action<string> start, Action stop, Func<bool>? stillRequested)
    {
        long started = Environment.TickCount64;
        try { start(":0"); }
        catch (AttachFailure failure) when (failure.Retryable && Environment.TickCount64 - started < 6000)
        {
            // A failed auto-attach has already added a device to the Go bus.
            // Only retry on a fresh bus after confirmed cleanup. Match the
            // numeric IPv4 host used by the UDE driver on the second attempt.
            stop();
            if (stillRequested?.Invoke() == false) return false;
            Console.WriteLine("BTH_DS_ATTACH_RETRY");
            Thread.Sleep(450);
            if (stillRequested?.Invoke() == false) return false;
            start("127.0.0.1:0");
        }
        return true;
    }

    private void StartOnce(bool autoAttach, string endpoint)
    {
        issue = AttachIssue.Unknown;
        nint address = Marshal.StringToCoTaskMemUTF8(endpoint);
        try
        {
            var cfg = new Config { Address = address, ConnectionTimeoutMs = 30000, DeviceConnectTimeoutMs = 5000, WriteFlushMs = 1 };
            if (startup(in cfg, out server, Marshal.GetFunctionPointerForDelegate(Logger)) == 0 || server == 0) throw new IOException("无法启动本机 USB/IP 回环服务，请检查本机网络及安全软件拦截记录。");
        }
        finally { Marshal.FreeCoTaskMem(address); }
        if (createBus(server, out bus) == 0 || bus == 0) throw new IOException("VIIPER 无法创建 USB 总线，请退出其他虚拟手柄程序后重试。");
        if (createDevice(server, out device, bus, autoAttach ? (byte)1 : (byte)0, 0, 0, 0) == 0 || device == 0)
        {
            if (device != 0) throw new IOException(Explain(issue));
            throw new AttachFailure(issue);
        }
        Volatile.Write(ref feedbackActive, 1);
        if (setCallback(device, Marshal.GetFunctionPointerForDelegate(callback), 0) == 0)
            throw new IOException("VIIPER could not enable its feedback callback.");
    }
    internal static void SelfTest()
    {
        if (Classify("DeviceIoControl failed: Access is denied.") != AttachIssue.Denied ||
            Classify("usbip.exe was not found in PATH") != AttachIssue.MissingClient ||
            Classify("discovery: no controller") != AttachIssue.Controller ||
            Classify("USB/IP 设备忙") != AttachIssue.Busy ||
            new AttachFailure(AttachIssue.Denied).Retryable ||
            !new AttachFailure(AttachIssue.Network).Retryable)
            throw new InvalidOperationException("USB/IP attach diagnostics failed.");

        List<string> calls = [];
        void Attempt(string endpoint)
        {
            calls.Add(endpoint);
            if (calls.Count == 1) throw new AttachFailure(AttachIssue.Network);
        }
        if (!AttachWithRetry(Attempt, () => calls.Add("close"), () => true)
            || !calls.SequenceEqual([":0", "close", "127.0.0.1:0"]))
            throw new InvalidOperationException("USB/IP clean retry failed.");
        calls.Clear();
        if (AttachWithRetry(Attempt, () => calls.Add("close"), () => false)
            || !calls.SequenceEqual([":0", "close"]))
            throw new InvalidOperationException("USB/IP stop during retry failed.");
        calls.Clear();
        try
        {
            AttachWithRetry(Attempt, () => throw new IOException("cleanup"), null);
            throw new InvalidOperationException("USB/IP retry ignored failed cleanup.");
        }
        catch (IOException ex) when (ex.Message == "cleanup" && calls.Count == 1) { }
    }

    public unsafe void Send(ReadOnlySpan<byte> data)
    {
        fixed (byte* ptr = data)
            if (input(device, ptr, (uint)data.Length) == 0) throw new IOException("VIIPER rejected DualSense input.");
    }
    private unsafe void Receive(nuint context, byte* buffer, uint length)
    {
        if (Volatile.Read(ref feedbackActive) == 0 || buffer == null || length is < 3 or > 128) return;
        Feedback.Accept(new ReadOnlySpan<byte>(buffer, (int)length), Stopwatch.GetTimestamp());
    }
    public void Stop()
    {
        Volatile.Write(ref feedbackActive, 0);
        bool ok = true;
        if (device != 0)
        {
            ok &= setCallback(device, 0, 0) != 0;
            ok &= removeDevice(device) != 0;
            device = 0;
        }
        if (bus != 0 && server != 0) { ok &= removeBus(server, bus) != 0; bus = 0; }
        if (server != 0) { ok &= closeServer(server) != 0; server = 0; }
        // Keep callback rooted for the full native/managed teardown.
        GC.KeepAlive(callback);
        if (!ok) throw new IOException("VIIPER did not confirm all USB resources were released.");
    }
}
