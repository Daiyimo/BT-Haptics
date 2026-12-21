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
    private long leftEffectAt, rightEffectAt;
    internal bool ReceivedTriggerBlock => leftEffectAt != 0 || rightEffectAt != 0;
    private static readonly long PulseLease = Stopwatch.Frequency * 350 / 1000;
    private int lastZoneL = -1, lastZoneR = -1;
    private string? lastRawL, lastRawR;
    private readonly byte[] lastOutL = new byte[5], lastOutR = new byte[5];
    private static readonly bool TriggerLog = Environment.GetEnvironmentVariable("BT_TRIGGER_LOG") == "1";

    // Raw DualSense trigger block exactly as the game sent it (mode, 10 parameter bytes).
    // Written only when the bytes change, so the session log stays small.
    private static void LogRaw(string side, ReadOnlySpan<byte> raw, ref string? last)
    {
        if (!TriggerLog) return;
        string hex = Convert.ToHexString(raw);
        if (hex == last) return;
        last = hex;
        Console.WriteLine($"TRIG_RAW side={side} mode=0x{raw[0]:X2} bytes={hex}");
    }

    // What is actually sent to the controller: active flag, hardware mode, start, force, param.
    private static void LogOut(string side, byte position, ReadOnlySpan<byte> now, byte[] last)
    {
        if (!TriggerLog || now.SequenceEqual(last)) return;
        now.CopyTo(last);
        Console.WriteLine($"TRIG_OUT side={side} pos={position} active={now[0]} hw_mode={now[1]} start={now[2]} force={now[3]} param={now[4]}");
    }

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
                    if ((p[0] & 8) != 0)
                    {
                        leftEffectAt = now;
                        UpdateTrigger(p[16..27], ref leftTrigger, ref lastZoneL);
                        LogRaw("L", p[16..27], ref lastRawL);
                    }
                    if ((p[0] & 4) != 0)
                    {
                        rightEffectAt = now;
                        UpdateTrigger(p[5..16], ref rightTrigger, ref lastZoneR);
                        LogRaw("R", p[5..16], ref lastRawR);
                    }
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

    private static void UpdateTrigger(ReadOnlySpan<byte> block, ref Trigger current, ref int zone)
    {
        // Some games resend the same effect every frame. Keep each side's hysteresis
        // until the effective curve changes, including an explicit release.
        var next = Trigger.Decode(block);
        if (next == current) return;
        current = next;
        zone = -1;
    }

    // Decodes DualSense USB HID adaptive trigger blocks (Nielk1 / Sony HID report format)
    // into Betop Kunpeng native hardware trigger commands (modes 1/2/3, 192-step zone scale),
    // with hysteresis-stabilized dynamic 10-zone ramping for variable 0x21 / 0x26 curves.
    private readonly record struct Trigger(byte HardwareMode, byte Start, byte Force, byte Param, int Mask = 0, uint Strength = 0, bool LowFreq = false)
    {
        private const int ZoneHysteresis = 4; // ±4 raw trigger units (~1.5% travel) prevents boundary chatter.

        // Betop native trigger zone scale: (zone * 192 + 4) / 10 (0..9 => 0,19,38,58,77,96,115,134,154,173).
        private static byte ScaleZone192(int zone) => (byte)((zone * 192 + 4) / 10);

        private static byte ScaleLegacyForce(byte raw) =>
            raw == 0 ? (byte)0
            : raw <= 10 ? (byte)((raw * 64 + 4) / 10)
            : Math.Min(raw, (byte)80);

        public static Trigger Decode(ReadOnlySpan<byte> e)
        {
            if (e.Length < 11) return default;
            switch (e[0])
            {
                case 0x00 or 0x05:
                    return default;

                case 0x01 or 0x11:
                {
                    byte force = ScaleLegacyForce(e[2]);
                    return force == 0 ? default : new(1, e[1], force, 0);
                }

                case 0x02 or 0x12:
                {
                    if (e[2] < e[1]) return default;
                    byte force = ScaleLegacyForce(e[3]);
                    if (force == 0) return default;
                    byte width = (byte)Math.Max(1, e[2] - e[1]);
                    return new(3, e[1], force, width);
                }

                case 0x06:
                {
                    if (e[1] == 0 || e[2] == 0) return default;
                    return new(2, e[3], Math.Min(e[2], (byte)80), Math.Min(e[1], (byte)63));
                }

                case 0x21:
                {
                    int mask = BinaryPrimitives.ReadUInt16LittleEndian(e[1..]);
                    if (mask is 0 or > 1023) return default;
                    int first = System.Numerics.BitOperations.TrailingZeroCount((uint)mask);
                    uint raw = BinaryPrimitives.ReadUInt32LittleEndian(e[3..]) & 0x3FFFFFFFu;
                    int minLevel = 9, maxLevel = 0;
                    for (int z = 0; z < 10; z++)
                    {
                        if ((mask & (1 << z)) == 0) continue;
                        int lvl = 1 + (int)((raw >> (3 * z)) & 7);
                        if (lvl < minLevel) minLevel = lvl;
                        if (lvl > maxLevel) maxLevel = lvl;
                    }
                    if (maxLevel == 0) return default;
                    byte start = ScaleZone192(first);
                    // Uniform curve => single static packet.
                    // Variable 10-zone slope => store mask & strength for live hysteresis-stabilized ramping.
                    return minLevel == maxLevel
                        ? new(1, start, (byte)(maxLevel * 8), 0)
                        : new(1, start, (byte)(maxLevel * 8), 0, mask, raw);
                }

                case 0x22:
                {
                    int mask = BinaryPrimitives.ReadUInt16LittleEndian(e[1..]);
                    if (mask is 0 or > 1023) return default;
                    int first = System.Numerics.BitOperations.TrailingZeroCount((uint)mask);
                    int last = System.Numerics.BitOperations.Log2((uint)mask);
                    byte start = ScaleZone192(first);
                    byte force = (byte)(8 + (e[3] & 7) * 8);
                    // High snap force with distinct end < 9 uses hardware detent mode 3; otherwise mode 1.
                    if (first < last && last < 9 && (e[3] & 0x30) == 0x30)
                    {
                        byte width = (byte)Math.Max(1, ScaleZone192(last) - start);
                        return new(3, start, force, width);
                    }
                    return new(1, start, force, 0);
                }

                case 0x23:
                {
                    int mask = BinaryPrimitives.ReadUInt16LittleEndian(e[1..]);
                    if (mask is 0 or > 1023 || e[4] == 0) return default;
                    int first = System.Numerics.BitOperations.TrailingZeroCount((uint)mask);
                    return new(2, ScaleZone192(first), 60, Math.Min(e[4], (byte)63));
                }

                case 0x25:
                {
                    int mask = BinaryPrimitives.ReadUInt16LittleEndian(e[1..]);
                    if (mask is 0 or > 1023 || System.Numerics.BitOperations.PopCount((uint)mask) < 2)
                        return default;
                    int first = System.Numerics.BitOperations.TrailingZeroCount((uint)mask);
                    int last = System.Numerics.BitOperations.Log2((uint)mask);
                    byte start = ScaleZone192(first);
                    byte width = (byte)Math.Max(1, ScaleZone192(last) - start);
                    byte force = (byte)(8 + (e[3] & 7) * 8);
                    return new(3, start, force, width);
                }

                case 0x26:
                {
                    int mask = BinaryPrimitives.ReadUInt16LittleEndian(e[1..]);
                    if (mask is 0 or > 1023 || e[9] == 0) return default;
                    uint raw = BinaryPrimitives.ReadUInt32LittleEndian(e[3..]) & 0x3FFFFFFFu;
                    Span<int> levels = stackalloc int[10];
                    levels.Clear();
                    int minLevel = 9, maxLevel = 0;
                    for (int z = 0; z < 10; z++)
                    {
                        if ((mask & (1 << z)) == 0) continue;
                        int lvl = 1 + (int)((raw >> (3 * z)) & 7);
                        levels[z] = lvl;
                        if (lvl < minLevel) minLevel = lvl;
                        if (lvl > maxLevel) maxLevel = lvl;
                    }
                    if (maxLevel == 0) return default;
                    int first = System.Numerics.BitOperations.TrailingZeroCount((uint)mask);
                    int startZone = first;
                    while (startZone < 9 && levels[startZone] * 2 < maxLevel) startZone++;
                    int sum = 0, count = 0;
                    for (int z = startZone; z < 10; z++)
                    {
                        if (levels[z] == 0) continue;
                        sum += levels[z];
                        count++;
                    }
                    if (count == 0) return default;
                    int force = (sum * 10 + count / 2) / count;
                    bool lowFreq = e[9] < 10;
                    if (lowFreq) force >>= 1;
                    force = Math.Clamp(force, 1, 80);
                    byte hz = Math.Min(e[9], (byte)63);
                    return minLevel == maxLevel
                        ? new(2, ScaleZone192(startZone), (byte)force, hz)
                        : new(2, ScaleZone192(startZone), (byte)force, hz, mask, raw, lowFreq);
                }

                case 0x27:
                {
                    int mask = BinaryPrimitives.ReadUInt16LittleEndian(e[1..]);
                    if (mask is 0 or > 1023 || e[4] == 0) return default;
                    int first = System.Numerics.BitOperations.TrailingZeroCount((uint)mask);
                    int ampA = e[3] & 7, ampB = (e[3] >> 3) & 7;
                    int avg = (ampA + ampB) >> 1;
                    byte force = (byte)Math.Clamp(10 + avg * 10, 1, 80);
                    return new(2, ScaleZone192(first), force, Math.Min(e[4], (byte)63));
                }

                default:
                    return default;
            }
        }

        private static int ResolveZone(byte position, ref int lastZone)
        {
            int rawZone = Math.Min(9, (position * 10) >> 8);
            if (lastZone < 0)
            {
                lastZone = rawZone;
                return rawZone;
            }
            // Cross every boundary passed on a fast pull, even if the last one is in its deadband.
            static int Boundary(int zone) => (zone * 256 + 9) / 10;
            while (lastZone < rawZone && position >= Boundary(lastZone + 1) + ZoneHysteresis) lastZone++;
            while (lastZone > rawZone && position <= Boundary(lastZone) - ZoneHysteresis) lastZone--;
            return lastZone;
        }

        public byte Write(Span<byte> dst, byte position, ref int lastZone)
        {
            dst.Clear();
            // DualSense adaptive trigger effects are stateful (latching) until 0x00/0x05 or a new mode.
            if (HardwareMode == 0 || Force == 0) return 0;
            byte outForce = Force;
            if (Mask != 0)
            {
                int zone = ResolveZone(position, ref lastZone);
                int first = System.Numerics.BitOperations.TrailingZeroCount((uint)Mask);
                int sampleZone = first;
                if (zone >= first)
                {
                    // Never drop to 0 across an empty intermediate gap: hold nearest active zone at or before current zone.
                    for (int z = zone; z >= first; z--)
                    {
                        if ((Mask & (1 << z)) != 0) { sampleZone = z; break; }
                    }
                }
                int level = 1 + (int)((Strength >> (3 * sampleZone)) & 7);
                if (HardwareMode == 1)
                {
                    outForce = (byte)(level * 8);
                }
                else if (HardwareMode == 2)
                {
                    int f = level * 10;
                    if (LowFreq) f >>= 1;
                    outForce = (byte)Math.Clamp(f, 1, 80);
                }
            }
            dst[0] = HardwareMode;
            dst[1] = Start;
            dst[2] = outForce;
            dst[3] = Param;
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
                // Vibration must be renewed by this side's trigger block. Grip,
                // audio and opposite-side packets cannot keep a lost stop alive.
                if (leftTrigger.HardwareMode == 2 && (now < leftEffectAt || now - leftEffectAt >= PulseLease))
                {
                    leftTrigger = default;
                    lastZoneL = -1;
                }
                if (rightTrigger.HardwareMode == 2 && (now < rightEffectAt || now - rightEffectAt >= PulseLease))
                {
                    rightTrigger = default;
                    lastZoneR = -1;
                }
                levels[4] = leftTrigger.Write(levels[6..10], lt, ref lastZoneL);
                levels[5] = rightTrigger.Write(levels[10..14], rt, ref lastZoneR);
                if (TriggerLog)
                {
                    Span<byte> o = stackalloc byte[5];
                    o[0] = levels[4]; levels[6..10].CopyTo(o[1..]);
                    LogOut("L", lt, o, lastOutL);
                    o[0] = levels[5]; levels[10..14].CopyTo(o[1..]);
                    LogOut("R", rt, o, lastOutR);
                }
            }
        }
    }

    private static void CheckRepeatedTriggerEffects()
    {
        var state = new Feedback();
        byte[] hid = new byte[33], levels = new byte[14];
        hid[0] = 1; hid[1] = 30; hid[3] = 12;
        hid[19] = 0x21; hid[8] = 0x26; hid[17] = 30;
        hid[20] = hid[9] = 3;
        hid[22] = hid[11] = 56; // Levels 1 and 8
        void Sample(byte lt, byte rt, int left, int right)
        {
            state.Accept(hid, 1);
            state.WriteLevels(levels, [0,0,0,0], true, 1, lt, rt);
            if (levels[8] != left || levels[12] != right)
                throw new InvalidDataException($"Repeated trigger effect mismatch at {lt}/{rt}: {levels[8]}/{levels[12]}");
        }
        Sample(25, 27, 8, 80);
        Sample(27, 25, 8, 80);
        Sample(30, 22, 64, 10);
        Sample(25, 27, 64, 10);
        hid[19] = 0x05;
        Sample(25, 27, 0, 10);
        hid[19] = 0x21;
        Sample(25, 27, 8, 10);
        Sample(52, 27, 64, 10); // Zone 1 crossed, zone 2 within hysteresis
        hid[22] = 48;
        Sample(25, 27, 8, 10); // New curve resets only the left zone
        hid[19] = hid[8] = 0;
        Sample(25, 27, 0, 0);
    }

    private static void CheckPulseExpiry()
    {
        var state = new Feedback();
        byte[] hid = new byte[33], levels = new byte[14];
        hid[0] = 1; hid[1] = 30; hid[3] = 12;
        hid[8] = 0x27; hid[9] = 3; hid[12] = 33;
        hid[19] = 0x21; hid[20] = 1;
        state.Accept(hid, 1);
        state.WriteLevels(levels, [0,0,0,0], true, PulseLease);
        if (levels[6] != 1 || levels[10] != 2) throw new InvalidDataException("Missing trigger effect.");
        hid[3] = 1;
        state.Accept(hid, PulseLease);
        state.WriteLevels(levels, [0,0,0,0], true, PulseLease + 1);
        if (levels[6] != 1 || levels[5] != 0 || levels[10] != 0) throw new InvalidDataException("Stale pulse kept alive.");
        hid[3] = 4;
        state.Accept(hid, PulseLease + 2);
        state.WriteLevels(levels, [0,0,0,0], true, PulseLease + 3);
        if (levels[10] != 2) throw new InvalidDataException("Fresh pulse did not restart.");
    }

    internal static void SelfTest()
    {
        CheckRepeatedTriggerEffects();
        CheckPulseExpiry();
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
        // 0x25 Weapon maps to hardware step mode 3 with 192-scale (start=38, force=64, width=96)
        // and stays latched across time and trigger travel until the game sends 0x00/0x05 or a new mode.
        state.WriteLevels(levels, [0,0,0,0], true, now, 0);
        Check(levels[4] == 255 && levels[6] == 3 && levels[7] == 38 && levels[8] == 64 && levels[9] == 96);
        state.WriteLevels(levels, [0,0,0,0], true, now + Stopwatch.Frequency, 0);
        Check(levels[4] == 255 && levels[6] == 3 && levels[7] == 38 && levels[8] == 64 && levels[9] == 96);
        state.WriteLevels(levels, [0,0,0,0], true, now, 190);
        Check(levels[4] == 255 && levels[6] == 3 && levels[7] == 38 && levels[8] == 64 && levels[9] == 96);
        // Multi-bit 0x25 mask (3 bits set) is also accepted
        hid[20] = 0b10010100;
        state.Accept(hid, now);
        state.WriteLevels(levels, [0,0,0,0], true, now, 100);
        Check(levels[4] == 255 && levels[6] == 3 && levels[7] == 38 && levels[8] == 64 && levels[9] == 96);
        // 0x21 variable slope (zone 0=lvl1 -> 8, zone 1=lvl8 -> 64) ramps dynamically with hysteresis
        hid[19] = 0x21; hid[20] = 3; hid[22] = 56;
        state.Accept(hid, now);
        state.WriteLevels(levels, [0,0,0,0], true, now, 0);
        Check(levels[6] == 1 && levels[7] == 0 && levels[8] == 8);
        // Crossing boundary (zone 1 starts at 26) + hysteresis (+4 => 30) transitions to 64
        state.WriteLevels(levels, [0,0,0,0], true, now, 27);
        Check(levels[8] == 8);
        state.WriteLevels(levels, [0,0,0,0], true, now, 32);
        Check(levels[8] == 64);
        // Star Wars Racer L2 brake curve (21 E4 03 00 00 44 1A): holds across empty zones 3 & 4 without dropping to 0
        Array.Clear(hid, 19, 11);
        hid[19] = 0x21; hid[20] = 0xE4; hid[21] = 0x03; hid[24] = 0x44; hid[25] = 0x1A;
        state.Accept(hid, now);
        state.WriteLevels(levels, [0,0,0,0], true, now, 0);
        Check(levels[6] == 1 && levels[7] == 38 && levels[8] == 8);
        state.WriteLevels(levels, [0,0,0,0], true, now, 85); // empty zone 3 -> holds zone 2 (8), never 0
        Check(levels[4] == 255 && levels[8] == 8);
        state.WriteLevels(levels, [0,0,0,0], true, now, 165); // zone 6 -> level 2 (16)
        Check(levels[8] == 16);
        state.WriteLevels(levels, [0,0,0,0], true, now, 220); // zone 8 -> level 3 (24)
        Check(levels[8] == 24);
        state.WriteLevels(levels, [0,0,0,0], true, now, 245); // zone 9 -> level 4 (32)
        Check(levels[8] == 32);
        // 0x11 Limited_Feedback & 0x12 Limited_Weapon compatibility
        Array.Clear(hid, 19, 11);
        hid[19] = 0x11; hid[20] = 40; hid[21] = 8;
        state.Accept(hid, now);
        state.WriteLevels(levels, [0,0,0,0], true, now, 0);
        Check(levels[6] == 1 && levels[7] == 40 && levels[8] == 51);
        Array.Clear(hid, 19, 11);
        hid[19] = 0x12; hid[20] = 40; hid[21] = 120; hid[22] = 10;
        state.Accept(hid, now);
        state.WriteLevels(levels, [0,0,0,0], true, now, 0);
        Check(levels[6] == 3 && levels[7] == 40 && levels[8] == 64 && levels[9] == 80);
        // 0x22 Bow with high snap (0x30 bits set) and end < 9 maps to hardware step mode 3
        hid[19] = 0x22; hid[20] = 0b10000100; hid[21] = 0; hid[22] = (7 << 3) | 3;
        state.Accept(hid, now);
        state.WriteLevels(levels, [0,0,0,0], true, now, 60);
        Check(levels[4] == 255 && levels[6] == 3 && levels[7] == 38 && levels[8] == 32 && levels[9] == 96);
        // 0x27 Machine: 10 + ((ampA+ampB)/2)*10, start=ScaleZone192(first)
        hid[19] = 0x27; hid[20] = 0b10000100; hid[22] = (7 << 3) | 5; hid[23] = 40;
        state.Accept(hid, now);
        state.WriteLevels(levels, [0,0,0,0], true, now, 100);
        Check(levels[4] == 255 && levels[6] == 2 && levels[7] == 38 && levels[8] == 70 && levels[9] == 40);
        // 0x01 Simple Feedback & 0x02 Simple Weapon (mode 3) & 0x06 Simple Vibration
        Array.Clear(hid, 19, 11);
        hid[19] = 0x01; hid[20] = 64; hid[21] = 255;
        state.Accept(hid, now);
        state.WriteLevels(levels, [0,0,0,0], true, now, 0);
        Check(levels[4] == 255 && levels[6] == 1 && levels[7] == 64 && levels[8] == 80);
        Array.Clear(hid, 19, 11);
        hid[19] = 0x02; hid[20] = 64; hid[21] = 160; hid[22] = 255;
        state.Accept(hid, now);
        state.WriteLevels(levels, [0,0,0,0], true, now, 100);
        Check(levels[4] == 255 && levels[6] == 3 && levels[7] == 64 && levels[8] == 80 && levels[9] == 96);
        Array.Clear(hid, 19, 11);
        hid[19] = 0x06; hid[20] = 35; hid[21] = 63; hid[22] = 64;
        state.Accept(hid, now);
        state.WriteLevels(levels, [0,0,0,0], true, now, 120);
        Check(levels[4] == 255 && levels[6] == 2 && levels[7] == 64 && levels[8] == 63 && levels[9] == 35);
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
