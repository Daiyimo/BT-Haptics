// SPDX-License-Identifier: GPL-3.0-only
using System.Buffers.Binary;
using System.Diagnostics;

// Frame layout from third_party/libviiper/viiper-v0.7.0-asb14.patch.
// HID fields are optional updates. Audio silence must not cancel active HID output.
internal sealed class Feedback
{
    private readonly object gate = new();
    private Sample rumble, energy, transient, wave, edges;
    private uint sequence;
    private int waveKind;
    private Trigger leftTrigger, rightTrigger;

    private readonly record struct Sample(int Left, int Right, long At)
    {
        public Sample Read(long now) =>
            now >= At && Stopwatch.GetElapsedTime(At, now).TotalMilliseconds < 120 ? this : default;
    }

    internal bool Accept(ReadOnlySpan<byte> frame, long now)
    {
        if (frame.Length < 3 || BinaryPrimitives.ReadUInt16LittleEndian(frame[1..]) != frame.Length - 3)
            return false;
        var p = frame[3..];
        lock (gate)
        {
            switch (frame[0])
            {
                case 1 when p.Length == 30:
                    if ((p[0] & 1) != 0 || (p[4] & 4) != 0)
                        rumble = new(p[3] * 257, p[2] * 257, now);
                    if ((p[0] & 8) != 0) leftTrigger = Trigger.Decode(p[16..27], now);
                    if ((p[0] & 4) != 0) rightTrigger = Trigger.Decode(p[5..16], now);
                    return true;
                case 2 when p.Length == 16:
                    energy = Pair(p[4..], now);
                    transient = Pair(p[12..], now);
                    return true;
                case 3 when p.Length is 36 or 64:
                case 4 when p.Length == 96:
                    // The trailing measurements also contain speaker peaks. Only
                    // the signed, interleaved haptic samples are motor input.
                    uint seq = BinaryPrimitives.ReadUInt32LittleEndian(p);
                    if (waveKind == frame[0] && Fresh(wave.At, now) && unchecked((int)(seq - sequence)) <= 0)
                        return false;
                    waveKind = frame[0];
                    sequence = seq;
                    var pcm = p.Slice(4, frame[0] == 3 ? 32 : 64);
                    var l = Analyze(pcm, 0);
                    var r = Analyze(pcm, 2);
                    wave = new(l.Rms, r.Rms, now);
                    edges = new(l.Edge, r.Edge, now);
                    return true;
                default:
                    return false;
            }
        }
    }

    private static Sample Pair(ReadOnlySpan<byte> p, long now) =>
        new(BinaryPrimitives.ReadUInt16LittleEndian(p), BinaryPrimitives.ReadUInt16LittleEndian(p[2..]), now);

    private static bool Fresh(long at, long now) =>
        now >= at && Stopwatch.GetElapsedTime(at, now).TotalMilliseconds < 120;

    private static (int Rms, int Edge) Analyze(ReadOnlySpan<byte> pcm, int offset)
    {
        long power = 0;
        int delta = 0, previous = 0;
        for (int i = offset; i < pcm.Length; i += 4)
        {
            int value = BinaryPrimitives.ReadInt16LittleEndian(pcm[i..]);
            power += (long)value * value;
            if (i != offset) delta = Math.Max(delta, Math.Abs(value - previous));
            previous = value;
        }
        return (Math.Min(65535, (int)(2 * Math.Sqrt(power / (pcm.Length / 4.0)))), delta);
    }

    // ASB zone mask, ten packed three-bit strengths, or a bounded two-zone effect.
    // Actual force stays capped at 12 on both sides, including after IPC decoding.
    private readonly record struct Trigger(byte Kind, int Mask, uint Strength, byte Hz, long At)
    {
        public static Trigger Decode(ReadOnlySpan<byte> e, long now)
        {
            int mask = BinaryPrimitives.ReadUInt16LittleEndian(e[1..]);
            if (mask is 0 or > 1023 || e[0] is not (0x21 or 0x25 or 0x26)
                || (e[0] == 0x26 && e[9] == 0)
                || (e[0] == 0x25 && System.Numerics.BitOperations.PopCount((uint)mask) != 2))
                return default;
            return new(e[0], mask, BinaryPrimitives.ReadUInt32LittleEndian(e[3..]), e[9], now);
        }

        public byte Write(Span<byte> dst, byte position, long now)
        {
            dst.Clear();
            if (Mask == 0 || !Fresh(At, now)) return 0;
            int zone = position * 10 >> 8;
            int first = System.Numerics.BitOperations.TrailingZeroCount((uint)Mask);
            if (Kind == 0x25)
            {
                if (zone < first || zone >= System.Numerics.BitOperations.Log2((uint)Mask)) return 0;
            }
            else if ((Mask & (1 << zone)) == 0) return 0;
            int strength = 1 + (int)((Strength >> (Kind == 0x25 ? 0 : 3 * zone)) & 7);
            dst[0] = (byte)(Kind == 0x26 ? 2 : 1);
            dst[1] = (byte)(first * 4);
            dst[2] = (byte)((strength * 12 + 7) / 8);
            dst[3] = Kind == 0x26 ? Math.Min(Hz, (byte)63) : (byte)0;
            return 255;
        }
    }

    internal (ushort Left, ushort Right) Grips(long now)
    {
        lock (gate)
        {
            var hid = rumble.Read(now);
            var audio = waveKind != 0 && Fresh(wave.At, now) ? wave : energy.Read(now);
            return ((ushort)Math.Max(hid.Left, audio.Left), (ushort)Math.Max(hid.Right, audio.Right));
        }
    }

    internal void WriteLevels(Span<byte> levels, ReadOnlySpan<int> gains, bool triggers, long now, byte lt = 0, byte rt = 0)
    {
        static byte Scale(int value, int gain, int max) =>
            (byte)Math.Min(255, (value * Math.Clamp(gain, 0, max) + 12850) / 25700);
        lock (gate)
        {
            var (left, right) = Grips(now);
            var attack = waveKind != 0 && Fresh(wave.At, now) ? edges : transient.Read(now);
            var hid = rumble.Read(now);
            levels[0] = Scale(Math.Max(attack.Left, hid.Left / 2), gains[0], 100);
            levels[1] = Scale(Math.Max(attack.Right, hid.Right / 2), gains[1], 100);
            levels[2] = Scale(left, gains[2], 200);
            levels[3] = Scale(right, gains[3], 200);
            levels[4..14].Clear();
            if (triggers)
            {
                levels[4] = leftTrigger.Write(levels[6..10], lt, now);
                levels[5] = rightTrigger.Write(levels[10..14], rt, now);
            }
        }
    }

    internal static void SelfTest()
    {
        static void Check(bool ok, [System.Runtime.CompilerServices.CallerLineNumber] int line = 0) { if (!ok) throw new InvalidDataException($"ASB feedback self-test failed at {line}."); }
        var state = new Feedback();
        long now = Stopwatch.Frequency;
        byte[] hid = new byte[33];
        hid[0] = 1; hid[1] = 30; hid[3] = 13; hid[5] = 255; hid[6] = 10;
        hid[8] = 0x26; hid[9] = 1; hid[17] = 80; hid[19] = 0x21; hid[20] = 1;
        Check(state.Accept(hid, now) && state.Grips(now) == (2570, 65535));
        Check(!state.Accept(hid.AsSpan(0, 32), now));
        hid[1] = 29;
        Check(!state.Accept(hid.AsSpan(0, 32), now));
        byte[] audio = new byte[19];
        audio[0] = 2; audio[1] = 16; audio[7] = 0x34; audio[8] = 0x12;
        audio[15] = audio[16] = 255;
        Check(state.Accept(audio, now) && state.Grips(now) == (0x1234, 65535));
        byte[] levels = new byte[14];
        state.WriteLevels(levels, [100, 0, 200, 500], true, now);
        Check(levels.AsSpan(0, 6).SequenceEqual(new byte[] {255, 0, 36, 255, 255, 255}));
        Check(levels[6] == 1 && levels[10] == 2 && levels[13] == 63);
        hid[1] = 30; hid[3] = 8; hid[19] = 5;
        Check(state.Accept(hid, now));
        state.WriteLevels(levels, [0, 0, 0, 0], true, now);
        Check(levels.AsSpan(0, 6).SequenceEqual(new byte[] {0, 0, 0, 0, 0, 255}));
        state.WriteLevels(levels, [0, 0, 0, 0], false, now);
        Check(levels.All(x => x == 0));
        Check(state.Grips(now - 1) == default);
        hid[19] = 0x25; hid[20] = 0b10000100; hid[22] = 7;
        state.Accept(hid, now);
        state.WriteLevels(levels, [0,0,0,0], true, now, 80);
        Check(levels[4] == 255 && levels[6] == 1 && levels[7] == 8 && levels[8] == 12);
        state.WriteLevels(levels, [0,0,0,0], true, now, 190);
        Check(levels[4] == 0 && levels[6] == 0);
        hid[19] = 0x21; hid[20] = 3; hid[22] = 56;
        state.Accept(hid, now);
        state.WriteLevels(levels, [0,0,0,0], true, now, 0);
        Check(levels[8] == 2);
        state.WriteLevels(levels, [0,0,0,0], true, now, 26);
        Check(levels[8] == 12);
        state = new Feedback();
        foreach (int size in new[] {36, 64, 96})
        {
            var pcm = new byte[size + 3];
            pcm[0] = (byte)(size == 96 ? 4 : 3); pcm[1] = (byte)size;
            pcm[3] = (byte)size;
            for (int i = 7; i < (size == 96 ? 71 : 39); i += 4)
                BinaryPrimitives.WriteInt16LittleEndian(pcm.AsSpan(i), i % 8 == 7 ? short.MaxValue : short.MinValue);
            Check(state.Accept(pcm, now) && !state.Accept(pcm, now + 1));
            Check(!state.Accept(pcm.AsSpan(0, pcm.Length - 1), now));
            state.WriteLevels(levels, [100,100,100,100], false, now);
            Check(levels[0] == 255 && levels[2] == 255 && levels[1] == 0 && levels[3] == 0);
            pcm[3]++;
            pcm.AsSpan(7).Clear();
            Check(state.Accept(pcm, now) && state.Grips(now) == default);
        }
        state.WriteLevels(levels, [100, 100, 100, 100], true, now + Stopwatch.Frequency / 4);
        Check(levels.All(x => x == 0));
    }
}
