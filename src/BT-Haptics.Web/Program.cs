// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
namespace KP70Studio.Web;

internal static class Program
{
    [STAThread]
    private static int Main(string[] args) => Launcher.Run(args).GetAwaiter().GetResult();
}
