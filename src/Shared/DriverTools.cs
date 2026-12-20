// SPDX-License-Identifier: GPL-3.0-only
using Microsoft.Win32;

namespace BTHaptics.BridgeProtocol;

// Match the launcher, guard and worker. Use machine installation locations,
// never a user-provided executable name or the current working directory.
internal static class DriverTools
{
    internal static string? HidHideCli() => Locate("HidHide", @"Nefarius Software Solutions\HidHide",
        [@"x64\HidHideCLI.exe", "HidHideCLI.exe", @"x86\HidHideCLI.exe"]);

    internal static string? Usbip() => Locate("USBip", "USBip", ["usbip.exe"]);

    private static string? Locate(string product, string folder, string[] binaries)
    {
        if (!OperatingSystem.IsWindows()) return null;
        foreach (var root in new[] { Environment.SpecialFolder.ProgramFiles, Environment.SpecialFolder.ProgramFilesX86 })
        {
            string path = Environment.GetFolderPath(root);
            if (path.Length > 0 && FindIn(Path.Combine(path, folder), binaries) is { } found) return found;
        }
        foreach (var view in new[] { RegistryView.Registry64, RegistryView.Registry32 })
        {
            try
            {
                using var machine = RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, view);
                using var apps = machine.OpenSubKey(@"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall");
                if (apps is null) continue;
                foreach (var id in apps.GetSubKeyNames())
                {
                    using var app = apps.OpenSubKey(id);
                    if (app?.GetValue("DisplayName") is not string name ||
                        !(name.Equals(product, StringComparison.OrdinalIgnoreCase) ||
                          name.StartsWith(product + " ", StringComparison.OrdinalIgnoreCase))) continue;
                    if (app.GetValue("InstallLocation") is string location &&
                        FindIn(location.Trim().Trim('"'), binaries) is { } found) return found;
                }
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or System.Security.SecurityException) { }
        }
        return null;
    }

    internal static string? FindIn(string root, string[] binaries)
    {
        if (!Path.IsPathFullyQualified(root) || root.StartsWith('\\') || root.StartsWith('/') || root.Contains(';')) return null;
        return binaries.Select(file => Path.Combine(root, file)).FirstOrDefault(File.Exists);
    }
}
