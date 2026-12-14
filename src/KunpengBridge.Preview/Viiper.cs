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
    public FeedbackMailbox Grips { get; } = new();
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
    public void Start(bool autoAttach)
    {
        nint address = Marshal.StringToCoTaskMemUTF8(":0");
        try
        {
            var cfg = new Config { Address = address, ConnectionTimeoutMs = 30000, DeviceConnectTimeoutMs = 5000, WriteFlushMs = 1 };
            if (startup(in cfg, out server, 0) == 0 || server == 0) throw new IOException("VIIPER could not start loopback USB/IP.");
        }
        finally { Marshal.FreeCoTaskMem(address); }
        if (createBus(server, out bus) == 0 || bus == 0) throw new IOException("VIIPER could not create a USB bus.");
        if (createDevice(server, out device, bus, autoAttach ? (byte)1 : (byte)0, 0, 0, 0) == 0 || device == 0)
            throw new IOException("VIIPER could not create or attach the DualSense. An existing usbip-win2 UDE setup is required.");
        Volatile.Write(ref feedbackActive, 1);
        if (setCallback(device, Marshal.GetFunctionPointerForDelegate(callback), 0) == 0)
            throw new IOException("VIIPER could not enable its feedback callback.");
    }
    public unsafe void Send(ReadOnlySpan<byte> data)
    {
        fixed (byte* ptr = data)
            if (input(device, ptr, (uint)data.Length) == 0) throw new IOException("VIIPER rejected DualSense input.");
    }
    private unsafe void Receive(nuint context, byte* buffer, uint length)
    {
        if (Volatile.Read(ref feedbackActive) == 0 || buffer == null || length is < 3 or > 128) return;
        if (Protocol.TryReadGrips(new ReadOnlySpan<byte>(buffer, (int)length), out var grips))
            Grips.Store(grips, Stopwatch.GetTimestamp());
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
