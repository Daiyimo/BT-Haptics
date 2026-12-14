// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
namespace BTHaptics.BridgeProtocol;

internal static class LoopbackContract
{
    public const string MapPrefix = @"Local\BTHaptics.DsLoopback.v1.";
    public const string NativePrefix = @"Local\BTHaptics.DsNative.v1.";
    public const int Size = 32;
    public const int StopOffset = 0;
    // Reused only in the explicitly selected loopback protocol, not the legacy bridge.
    public const int LeaseOffset = 24;
    public const uint LeaseMs = 1500;
    public const string Ready = "BTH_LOOPBACK_READY v1";
    public const string Pulse = "BTH_LOOPBACK_PULSE v1";
    public const string Closed = "BTH_LOOPBACK_CLOSED v1";

    public static bool ValidMapName(string name, bool native = false)
    {
        string prefix = native ? NativePrefix : MapPrefix;
        return name.StartsWith(prefix, StringComparison.Ordinal)
            && Guid.TryParseExact(name.AsSpan(prefix.Length), "N", out _);
    }
    public static bool HasLease(int now, int renew) => unchecked((uint)(now - renew)) < LeaseMs;
    // A concurrent renewal can make the lease newer than a tick sampled just before.
    // Read the lease first so a fresh renewal is never mistaken for a huge age.
    public static bool HasLiveLease(Func<int> readLease, Func<int> readNow)
    {
        int lease = readLease();
        return HasLease(readNow(), lease);
    }
}
