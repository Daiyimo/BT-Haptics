// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Globalization;
using System.Runtime.InteropServices;

namespace KP70Studio.Core;

public static class XInputInterop
{
    [StructLayout(LayoutKind.Explicit, Size = 16)]
    private struct PadState
    {
        [FieldOffset(4)]
        public uint ButtonsAndTriggers;
        [FieldOffset(8)] public short LeftX;
        [FieldOffset(10)] public short LeftY;
        [FieldOffset(12)] public short RightX;
        [FieldOffset(14)] public short RightY;
    }

    [StructLayout(LayoutKind.Explicit, Size = 32)]
    private struct PadIdentity
    {
        [FieldOffset(20)]
        public ushort Vendor;

        [FieldOffset(22)]
        public ushort Product;
    }

    [DllImport("xinput1_4.dll")]
    private static extern uint XInputGetState(uint slot, out PadState state);

    [DllImport("xinput1_4.dll", EntryPoint = "#108")]
    private static extern uint GetPadIdentity(uint reserved, uint slot, uint flags, out PadIdentity identity);

    [DllImport("xinput1_4.dll")]
    private static extern uint XInputSetState(uint slot, ref uint vibration);

    internal static bool HasUniqueDevice(string pid)
    {
        if (!ushort.TryParse(pid, NumberStyles.HexNumber, CultureInfo.InvariantCulture, out ushort product)) return false;
        try { return Enumerable.Range(0, 4).Count(slot => MatchesPad((uint)slot, product)) == 1; }
        catch (EntryPointNotFoundException) { return false; }
        catch (DllNotFoundException) { return false; }
    }

    // The test page may open before the browser exposes navigator.getGamepads().
    // Only read an unambiguous Beitong slot. Never fall back to a generic Xbox pad.
    internal static NativeButtonState? ReadTestInput(DeviceInfo device)
    {
        if (!ushort.TryParse(device.Pid, NumberStyles.HexNumber, CultureInfo.InvariantCulture, out ushort product))
            return null;
        try
        {
            PadState? sample = null;
            for (uint slot = 0; slot < 4; slot++)
            {
                if (XInputGetState(slot, out PadState input) != 0 || !MatchesPad(slot, product)) continue;
                if (sample.HasValue) return null;
                sample = input;
            }
            return sample is PadState s ? DecodeTestInput(device.Id, s.ButtonsAndTriggers,
                s.LeftX, s.LeftY, s.RightX, s.RightY) : null;
        }
        catch (Exception ex) when (ex is EntryPointNotFoundException or DllNotFoundException) { return null; }
    }

    internal static NativeButtonState DecodeTestInput(string id, uint packed, short lx, short ly, short rx, short ry)
    {
        // Translate XINPUT_GAMEPAD into the standard indices used by the diagram.
        int bits = (int)(packed & 0xffff);
        int buttons = (bits >> 12) | ((bits & 0x300) >> 4) | ((bits & 0x0f) << 12)
            | ((bits & 0x10) << 5) | ((bits & 0x20) << 3) | ((bits & 0xc0) << 4);
        static double Axis(short raw) => raw / (raw < 0 ? 32768d : 32767d);
        return new(id, true, 0, "XInput 已连接", buttons,
            [Axis(lx), -Axis(ly), Axis(rx), -Axis(ry)], [(int)(packed >> 16 & 255), (int)(packed >> 24)]);
    }

    public static bool CanUseRustGrip(DeviceInfo device, Profile profile)
    {
        return device.Input && profile.GripOnly && HasUniqueDevice(device.Pid);
    }

    public static async Task PlayModeCue(DeviceInfo device, int count)
    {
        if (count <= 0 || !ushort.TryParse(device.Pid, NumberStyles.HexNumber, CultureInfo.InvariantCulture, out ushort product))
            return;
        try
        {
            uint[] slots = Enumerable.Range(0, 4)
                .Select(slot => (uint)slot)
                .Where(slot => MatchesPad(slot, product))
                .ToArray();
            if (slots.Length != 1) return;
            uint slot = slots[0];
            uint on = 1073758208;
            uint off = 0;
            for (int pulse = 0; pulse < Math.Clamp(count, 0, 5); pulse++)
            {
                if (!MatchesPad(slot, product) || XInputSetState(slot, ref on) != 0) return;
                try
                {
                    await Task.Delay(95);
                }
                finally
                {
                    if (MatchesPad(slot, product)) XInputSetState(slot, ref off);
                }
                if (pulse + 1 < count) await Task.Delay(85);
            }
        }
        catch (EntryPointNotFoundException)
        {
        }
    }

    public static uint? ReadButtons(DeviceInfo? device)
    {
        ushort product = 0;
        if (device is not null && !ushort.TryParse(device.Pid, NumberStyles.HexNumber, CultureInfo.InvariantCulture, out product))
            return null;
        uint? selected = null;
        uint? fallback = null;
        int connected = 0;
        for (uint slot = 0; slot < 4; slot++)
        {
            if (XInputGetState(slot, out PadState state) != 0) continue;
            connected++;
            PadIdentity identity = default;
            try
            {
                if (GetPadIdentity(1, slot, 0, out identity) != 0) identity = default;
            }
            catch (EntryPointNotFoundException)
            {
                identity = default;
            }
            if (identity.Vendor == 8380 && (product == 0 || product == identity.Product))
            {
                if (selected.HasValue) return null;
                selected = ShortcutButtons(state.ButtonsAndTriggers);
            }
            else if (identity.Vendor is 0 or 1118)
            {
                fallback = ShortcutButtons(state.ButtonsAndTriggers);
            }
        }
        if (selected.HasValue) return selected;
        return connected == 1 && device is not null ? fallback : null;
    }

    private static bool MatchesPad(uint slot, ushort product) =>
        GetPadIdentity(1, slot, 0, out PadIdentity identity) == 0
        && identity.Vendor == 8380
        && identity.Product == product;

    private static uint ShortcutButtons(uint packed) =>
        (packed & 0xF3FF)
        | (uint)(((packed >> 16) & 0xFF) >= 128 ? 65536 : 0)
        | (uint)((packed >> 24 >= 128) ? 131072 : 0);
}
