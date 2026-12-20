// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Buffers.Binary;
using System.Diagnostics;
using System.Globalization;
using System.Runtime.InteropServices;

return Bridge.Run(args);

internal static class Bridge
{
    public static int Run(string[] args)
    {
        try
        {
            if (args is ["--self-test"])
            {
                Viiper.SelfTest();
                Protocol.SelfTest();
                Feedback.SelfTest();
                Motion.SelfTest();
                Isolation.SelfTest();
                Console.WriteLine("PASS: ASB input/feedback, motion, scaling, expiry and simulated isolation recovery");
                return 0;
            }
            if (args is ["--self-test-isolation-guard", var selfTestMutex]) return Isolation.RunSelfTestGuard(selfTestMutex);
            if (!OperatingSystem.IsWindows() || RuntimeInformation.ProcessArchitecture != Architecture.X64)
                throw new PlatformNotSupportedException("Windows x64 required.");
            if (args is ["--isolation-guard" or "--recover-isolation", ..]) return Isolation.RunGuard(args);
            if (args is ["--test-output", var engine])
            {
                NativeOutput.SelfTest(engine);
                return 0;
            }
            if (args is ["--bench-feedback", var benchEngine])
            {
                NativeOutput.Benchmark(benchEngine);
                return 0;
            }
            if (args is ["--web-loopback-v1" or "--web-native-v1", ..])
                return ManagedLoopback.Run(args);
            if (args is ["--loopback-test", var testDll])
            {
                var test = new Viiper(testDll);
                try
                {
                    test.Start(autoAttach: false);
                    Span<byte> neutral = stackalloc byte[33];
                    Protocol.WriteInput(neutral, default);
                    test.Send(neutral);
                }
                finally { test.Stop(); }
                Console.WriteLine("PASS: native loopback lifecycle with auto-attach disabled");
                return 0;
            }
            if (args is ["--probe-library", var dll])
            {
                var api = new Viiper(dll);
                Console.WriteLine($"libVIIPER ASB ABI {api.Version}; no USB device created");
                return 0;
            }
            if (args is not ["--preview", "--pid", var pidText, "--library", var library]
                || !ushort.TryParse(pidText, NumberStyles.HexNumber, CultureInfo.InvariantCulture, out ushort pid)
                || pid == 0)
                throw new ArgumentException("Use --self-test or --probe-library <path>. Hardware preview: --preview --pid <hex> --library <path>. No automatic HidHide isolation.");
            using var singleton = new Mutex(false, @"Local\KunpengDS5.Control", out bool first);
            if (!first) throw new InvalidOperationException("Another BT-Haptics DualSense session is running.");
            uint slot = Pad.FindUnique(pid);
            byte[] input = new byte[33];
            long sent = 0;
            ushort lastLeft = 0, lastRight = 0;
            using var stopping = new CancellationTokenSource();
            ConsoleCancelEventHandler onCancel = (_, e) => { e.Cancel = true; stopping.Cancel(); };
            Console.CancelKeyPress += onCancel;
            var apiDevice = new Viiper(library);
            var clock = Stopwatch.StartNew();
            try
            {
                apiDevice.Start(autoAttach: true);
                Protocol.WriteInput(input, default);
                apiDevice.Send(input);
                Console.WriteLine("PREVIEW_READY basic input and grip feedback; no auto-isolation, gyro, or adaptive triggers");
                using var cadence = new BridgeCadence();
                while (!stopping.IsCancellationRequested)
                {
                    if (Pad.FindUnique(pid) != slot || Pad.GetState(slot, out var state) != 0)
                        throw new IOException("Selected Kunpeng XInput slot is no longer unique or connected.");
                    Protocol.WriteInput(input, state.Gamepad);
                    apiDevice.Send(input);
                    sent++;
                    var (left, right) = apiDevice.Feedback.Grips(Stopwatch.GetTimestamp());
                    if (left != lastLeft || right != lastRight)
                    {
                        Pad.Write(slot, left, right);
                        (lastLeft, lastRight) = (left, right);
                    }
                    cadence.WaitForNextFrame();
                }
                Console.WriteLine($"INPUT_RATE elapsed_ms={clock.ElapsedMilliseconds} ds_writes={sent}");
            }
            finally
            {
                Console.CancelKeyPress -= onCancel;
                try
                {
                    if (Pad.Matches(slot, pid)) Pad.Write(slot, 0, 0);
                }
                finally { apiDevice.Stop(); }
            }
            return 0;
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine(ex.Message);
            return 1;
        }
    }
}

internal static class Pad
{
    [StructLayout(LayoutKind.Sequential)]
    internal struct Controls
    {
        public ushort Buttons;
        public byte Lt, Rt;
        public short Lx, Ly, Rx, Ry;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct State
    {
        public uint Packet;
        public Controls Gamepad;
    }

    [StructLayout(LayoutKind.Explicit, Size = 32)]
    private struct Identity
    {
        [FieldOffset(20)] public ushort Vendor;
        [FieldOffset(22)] public ushort Product;
    }

    [DllImport("xinput1_4.dll", EntryPoint = "XInputGetState", ExactSpelling = true)]
    internal static extern uint GetState(uint slot, out State state);
    [DllImport("xinput1_4.dll", EntryPoint = "#108", ExactSpelling = true)]
    private static extern uint GetIdentity(uint reserved, uint slot, uint flags, out Identity identity);
    [DllImport("xinput1_4.dll", EntryPoint = "XInputSetState", ExactSpelling = true)]
    private static extern uint SetState(uint slot, in uint vibration);

    internal static bool Matches(uint slot, ushort pid) =>
        GetIdentity(1, slot, 0, out var identity) == 0 && identity.Vendor == 0x20BC && identity.Product == pid;

    internal static uint FindUnique(ushort pid)
    {
        uint found = uint.MaxValue;
        for (uint slot = 0; slot < 4; slot++)
        {
            if (!Matches(slot, pid)) continue;
            if (found != uint.MaxValue) throw new IOException("Multiple Kunpeng XInput controllers match the selected PID.");
            found = slot;
        }
        if (found == uint.MaxValue) throw new IOException("No supported Kunpeng XInput controller matches the selected PID.");
        return found;
    }

    internal static void Write(uint slot, ushort left, ushort right)
    {
        uint packed = ((uint)right << 16) | left;
        if (SetState(slot, in packed) != 0) throw new IOException("XInput grip output failed.");
    }
}
internal static class Protocol
{
    private static byte Axis(short value) => (byte)(((int)value + 32768) >> 8);
    private static byte InvertedY(short value) => (byte)Math.Clamp((32768 - (int)value) >> 8, 0, 255);

    internal static void WriteInput(Span<byte> dst, Pad.Controls pad)
    {
        dst.Clear();
        dst[0] = Axis(pad.Lx);
        dst[1] = InvertedY(pad.Ly);
        dst[2] = Axis(pad.Rx);
        dst[3] = InvertedY(pad.Ry);
        dst[4] = pad.Lt;
        dst[5] = pad.Rt;
        // ASB and XInput both encode up/down/left/right as bits 0/1/2/3.
        dst[6] = (byte)(pad.Buttons & 0x0f);
        ushort buttons = 0;
        Map(0x4000, 0x0010); Map(0x1000, 0x0020); Map(0x2000, 0x0040); Map(0x8000, 0x0080);
        Map(0x0100, 0x0100); Map(0x0200, 0x0200);
        Map(0x0020, 0x1000); Map(0x0010, 0x2000); Map(0x0040, 0x4000); Map(0x0080, 0x8000);
        if (pad.Lt > 30) buttons |= 0x0400;
        if (pad.Rt > 30) buttons |= 0x0800;
        BinaryPrimitives.WriteUInt16LittleEndian(dst[7..], buttons);
        dst[32] = 0xc0; // ASB 14: request interleaved 2 kHz haptic samples.
        void Map(ushort source, ushort target) { if ((pad.Buttons & source) != 0) buttons |= target; }
    }

    // Hold Back and move the right stick to drag. R3 adds a touchpad click.
    // Back on its own remains Share; an active gesture consumes the stick.
    internal static bool TouchActive(Pad.Controls pad) => (pad.Buttons & 0x20) != 0 &&
        ((pad.Buttons & 0x80) != 0 || Math.Abs((int)pad.Rx) >= 5000 || Math.Abs((int)pad.Ry) >= 5000);

    internal static void ApplyTouch(Span<byte> dst, Pad.Controls pad)
    {
        if (!TouchActive(pad)) return;
        bool click = (pad.Buttons & 0x80) != 0;
        dst[2] = dst[3] = 128;
        dst[8] &= 0x6f;
        if (click) dst[7] |= 2;
        BinaryPrimitives.WriteUInt16LittleEndian(dst[9..], (ushort)((pad.Rx + 32768) * 1920 / 65536));
        BinaryPrimitives.WriteUInt16LittleEndian(dst[11..], (ushort)((32767 - pad.Ry) * 1080 / 65536));
        dst[13] = 1;
    }

    internal static void SelfTest()
    {
        static void Check(bool condition) { if (!condition) throw new InvalidDataException("Bridge self-test failed."); }
        Span<byte> frame = stackalloc byte[33];
        WriteInput(frame, default);
        Check(frame[..4].SequenceEqual(new byte[] {128,128,128,128}) && frame[6] == 0 && frame[32] == 0xc0);
        var touch = new Pad.Controls { Buttons = 0xa0, Rx = short.MaxValue, Ry = short.MinValue };
        Span<byte> original = stackalloc byte[33];
        var disabled = new BTHaptics.BridgeProtocol.StickFilter(new());
        var random = new Random(431);
        for (int i = 0; i < 256; i++)
        {
            short AxisSample() => (short)random.Next(-32768, 32768);
            var raw = new Pad.Controls { Lx = AxisSample(), Ly = AxisSample(), Rx = AxisSample(), Ry = AxisSample(),
                Buttons = (ushort)random.Next(65536), Lt = (byte)i, Rt = (byte)(255-i) };
            WriteInput(original, raw);
            ManagedLoopback.WriteMapped(frame, raw, disabled, disabled, 0.004, false);
            Check(frame.SequenceEqual(original));
        }
        var split = new BTHaptics.BridgeProtocol.StickTuning(true, ScaleX: 50,
            Right: new(true, ScaleX: 25), Lt: new(Inner: 30), Rt: new(Limit: 50));
        var left = new BTHaptics.BridgeProtocol.StickFilter(split);
        var right = new BTHaptics.BridgeProtocol.StickFilter(split.Right!);
        var test = new Pad.Controls { Lx = short.MaxValue, Rx = short.MaxValue, Lt = 70, Rt = 255 };
        ManagedLoopback.WriteMapped(frame, test, left, right, .004, false);
        Check(frame[0] == 192 && frame[2] == 160 && frame[4] == 0 && frame[5] == 128 && (frame[8] & 12) == 8);
        ManagedLoopback.WriteMapped(frame, touch, left, right, .004, true);
        Check(frame[2] == 128 && frame[3] == 128 && frame[13] == 1);
        var filtered = new BTHaptics.BridgeProtocol.StickFilter(new(Enabled: true, Limit: 50));
        ManagedLoopback.WriteMapped(frame, touch, filtered, filtered, 0.004, true);
        Check(frame[2] == 128 && frame[3] == 128 && frame[13] == 1);
        ManagedLoopback.WriteMapped(frame, new Pad.Controls { Lx = short.MaxValue }, filtered, filtered, 0.004, false);
        Check(frame[0] == 192);
        WriteInput(frame, touch);
        ApplyTouch(frame, touch);
        Check(frame[13] == 1 && frame[7] == 2 && frame[8] == 0 && frame[2] == 128
            && BinaryPrimitives.ReadUInt16LittleEndian(frame[9..]) == 1919
            && BinaryPrimitives.ReadUInt16LittleEndian(frame[11..]) == 1079);
        WriteInput(frame, default);
        Check(frame[13] == 0 && frame[7] == 0);
        WriteInput(frame, new Pad.Controls { Buttons = 0x1009, Lx = short.MinValue, Ly = short.MaxValue, Lt = 128 });
        Check(frame[0] == 0 && frame[1] == 0 && frame[4] == 128 && frame[6] == 9
            && BinaryPrimitives.ReadUInt16LittleEndian(frame[7..]) == 0x0420);
    }
}
