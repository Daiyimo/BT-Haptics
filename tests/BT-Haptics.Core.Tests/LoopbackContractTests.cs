// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using BTHaptics.BridgeProtocol;

namespace BT_Haptics.Core.Tests;

public sealed class LoopbackContractTests
{
    [Fact]
    public void OnlyPrivateVersionedGuidNamesAreAccepted()
    {
        Assert.True(LoopbackContract.ValidMapName(LoopbackContract.MapPrefix + Guid.NewGuid().ToString("N")));
        Assert.False(LoopbackContract.ValidMapName(LoopbackContract.MapPrefix + "../test"));
        Assert.False(LoopbackContract.ValidMapName(LoopbackContract.MapPrefix + Guid.NewGuid().ToString("D")));
        Assert.False(LoopbackContract.ValidMapName(@"Local\AudioRumble-DS-" + Guid.NewGuid().ToString("N")));
    }

    [Theory]
    [InlineData(0, true)]
    [InlineData(1499, true)]
    [InlineData(1500, false)]
    [InlineData(-1, false)]
    public void LeaseHandlesTickWrap(int elapsed, bool expected)
    {
        const int previous = int.MaxValue - 400;
        Assert.Equal(expected, LoopbackContract.HasLease(unchecked(previous + elapsed), previous));
    }
}
