// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Globalization;

namespace KP70Studio.Core;

public sealed partial class HapticSession
{
    internal static double? ParseVirtualReportRate(string line)
    {
        if (!line.StartsWith("INPUT_RATE ", StringComparison.Ordinal)) return null;
        long elapsed = 0;
        long writes = -1;
        foreach (string field in line.Split(' ', StringSplitOptions.RemoveEmptyEntries).Skip(1))
        {
            string[] pair = field.Split('=', 2);
            if (pair.Length != 2) continue;
            if (pair[0] == "elapsed_ms" && long.TryParse(pair[1], NumberStyles.Integer, CultureInfo.InvariantCulture, out long ms)) elapsed = ms;
            if (pair[0] == "ds_writes" && long.TryParse(pair[1], NumberStyles.Integer, CultureInfo.InvariantCulture, out long count)) writes = count;
        }
        return elapsed > 0 && writes >= 0 ? writes * 1000.0 / elapsed : null;
    }
}
