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
                Protocol.SelfTest();
                Console.WriteLine("PASS: ASB input/feedback, scaling and timeout");
                return 0;
            }
            if (!OperatingSystem.IsWindows() || RuntimeInformation.ProcessArchitecture != Architecture.X64)
                throw new PlatformNotSupportedException("Windows x64 required.");
            if (args is ["--web-loopback-v1", ..])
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
                while (!stopping.IsCancellationRequested)
                {
                    if (Pad.FindUnique(pid) != slot || Pad.GetState(slot, out var state) != 0)
                        throw new IOException("Selected Kunpeng XInput slot is no longer unique or connected.");
                    Protocol.WriteInput(input, state.Gamepad);
                    apiDevice.Send(input);
                    sent++;
                    var (left, right) = apiDevice.Grips.At(Stopwatch.GetTimestamp());
                    if (left != lastLeft || right != lastRight)
                    {
                        Pad.Write(slot, left, right);
                        (lastLeft, lastRight) = (left, right);
                    }
                    stopping.Token.WaitHandle.WaitOne(4);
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
        dst[31] = 100; // Virtual battery, not a physical measurement.
        void Map(ushort source, ushort target) { if ((pad.Buttons & source) != 0) buttons |= target; }
    }

    internal static bool TryReadGrips(ReadOnlySpan<byte> frame, out (ushort Left, ushort Right) grips)
    {
        grips = default;
        if (frame.Length < 3 || BinaryPrimitives.ReadUInt16LittleEndian(frame[1..]) != frame.Length - 3)
            return false;
        var payload = frame[3..];
        if (frame[0] == 1 && payload.Length >= 27 && ((payload[0] & 1) != 0 || (payload[4] & 4) != 0))
        {
            grips = ((ushort)(payload[3] * 257), (ushort)(payload[2] * 257));
            return true;
        }
        if (frame[0] == 2 && payload.Length == 16)
        {
            // ASB low-rate energy, not raw PCM or native six-channel output.
            grips = (BinaryPrimitives.ReadUInt16LittleEndian(payload[4..]),
                BinaryPrimitives.ReadUInt16LittleEndian(payload[6..]));
            return true;
        }
        return false;
    }

    internal static void SelfTest()
    {
        static void Check(bool condition) { if (!condition) throw new InvalidDataException("Bridge self-test failed."); }
        Span<byte> frame = stackalloc byte[33];
        WriteInput(frame, default);
        Check(frame[..4].SequenceEqual(new byte[] {128,128,128,128}) && frame[6] == 0 && frame[31] == 100);
        WriteInput(frame, new Pad.Controls { Buttons = 0x1009, Lx = short.MinValue, Ly = short.MaxValue, Lt = 128 });
        Check(frame[0] == 0 && frame[1] == 0 && frame[4] == 128 && frame[6] == 9
            && BinaryPrimitives.ReadUInt16LittleEndian(frame[7..]) == 0x0420);
        frame.Clear();
        var hid = frame[..30];
        hid[0] = 1; hid[1] = 27; hid[3] = 1; hid[5] = 255; hid[6] = 10;
        Check(TryReadGrips(hid, out var output) && output == (2570, 65535));
        Check(!TryReadGrips(hid[..^1], out _));
        hid[3] = 0;
        Check(!TryReadGrips(hid, out _));
        frame.Clear();
        var energy = frame[..19];
        energy[0] = 2; energy[1] = 16; energy[7] = 0x34; energy[8] = 0x12; energy[9] = 17;
        Check(TryReadGrips(energy, out output) && output == (0x1234, 17));
        var mailbox = new FeedbackMailbox();
        long initial = 12345;
        mailbox.Store(output, initial);
        Check(mailbox.At(initial) == output && mailbox.At(initial - 1) == default);
        Check(mailbox.At(initial + Stopwatch.Frequency / 4) == default);
        mailbox.Store(default, initial + 1);
        Check(mailbox.At(initial + 1) == default);
    }
}

internal sealed class FeedbackMailbox
{
    private readonly object gate = new();
    private (ushort, ushort) latest;
    private long at = -1;
    internal void Store((ushort, ushort) value, long now) { lock (gate) { latest = value; at = now; } }
    internal (ushort, ushort) At(long now)
    {
        lock (gate) return at >= 0 && now >= at && Stopwatch.GetElapsedTime(at, now).TotalMilliseconds < 120
            ? latest : default;
    }
}
