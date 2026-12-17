// SPDX-License-Identifier: GPL-3.0-only
using KP70Studio.Core;

namespace BT_Haptics.Core.Tests;

public sealed class DiagnosticsTests
{
    [Fact]
    public void MultipleReadersSeeOnePulseUntilExpiry()
    {
        var d = new OutputDiagnostics();
        d.Accept("D6 99 0 0 0 0 0 1 0 0 0 0 0 4 1 2 3 0 0", 0);
        const string quiet = "D6 0 0 0 0 0 0 1 0 0 0 0 0 0 1 2 3 0 0";
        d.Accept(quiet, 100);
        d.Accept(quiet + " 0", 105);
        d.Accept(quiet.Replace("D6 0", "D6 101"), 106);
        Assert.Equal(99, d.Read(150)!.Peaks[0]);
        Assert.Equal(4, d.Read(150)!.Reasons[0]);
        Assert.Equal(2, d.Read(150)!.History.Length);
        Assert.Equal(0, d.Read(251)!.Peaks[0]);
        Assert.Null(d.Read(351));
        for (int i = 0; i < 99; i++) d.Accept(quiet, 400+i);
        Assert.Equal(48, d.Read(500)!.History.Length);
        d.Clear();
        Assert.Null(d.Read(501));
    }
}
