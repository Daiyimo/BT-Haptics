// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using Microsoft.Win32.SafeHandles;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using KP70Studio.Core;

namespace KP70Studio.Web;

// A fresh local API token is issued for every launcher process. The same value
// is written for same-user tooling/E2E and handed to the browser via the URL hash.
internal static class ApiToken
{
    internal const string HeaderName = "X-BT-Haptics-Token";
    internal const string FileName = "api-token.txt";
    internal const string HashParameter = "bth-token";
    internal const int ByteCount = 24;
    private static readonly UTF8Encoding Utf8NoBom = new(false);

    internal static string FilePath => Path.Combine(AppPaths.ProfileDirectory, FileName);

    internal static string Create() =>
        Convert.ToHexString(RandomNumberGenerator.GetBytes(ByteCount)).ToLowerInvariant();

    internal static void Write(string path, string token)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        ArgumentException.ThrowIfNullOrEmpty(token);
        string fullPath = Path.GetFullPath(path);
        string directory = Path.GetDirectoryName(fullPath)!;
        Directory.CreateDirectory(directory);
        string temporary = Path.Combine(directory, $".api-token.{Guid.NewGuid():N}.tmp");
        try
        {
            File.WriteAllText(temporary, token, Utf8NoBom);
            // Windows may report access denied while the previous launcher's
            // delete-pending handle is closing. Retry only the atomic rename.
            for (int attempt = 0; ; attempt++)
            {
                try
                {
                    File.Move(temporary, fullPath, overwrite: true);
                    break;
                }
                catch (Exception error) when (attempt < 6 && (error is UnauthorizedAccessException ||
                    error is IOException { HResult: unchecked((int)0x80070020) or unchecked((int)0x80070021) }))
                {
                    Thread.Sleep(10 << attempt);
                }
            }
        }
        finally
        {
            try { File.Delete(temporary); }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException) { }
        }
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern SafeFileHandle CreateFileW(string path, uint access, FileShare share,
        IntPtr security, FileMode creation, uint flags, IntPtr template);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool SetFileInformationByHandle(SafeFileHandle handle, int infoClass,
        ref int deleteFile, uint size);

    // Best effort during shutdown: remove the file only while it still belongs to this process.
    internal static bool DeleteIfOwned(string path, string token)
    {
        if (string.IsNullOrEmpty(path) || string.IsNullOrEmpty(token)) return false;
        try
        {
            string fullPath = Path.GetFullPath(path);
            // Allow another launcher to atomically replace the path. Mark only the
            // file we actually read for deletion, never its replacement.
            const uint readAndDelete = 0x80000000 | 0x10000;
            const int dispositionInfo = 4;
            using var handle = CreateFileW(fullPath, readAndDelete, FileShare.Read | FileShare.Delete,
                IntPtr.Zero, FileMode.Open, 0, IntPtr.Zero);
            if (handle.IsInvalid) return false;
            using var stream = new FileStream(handle, FileAccess.Read);
            using var reader = new StreamReader(stream, Encoding.UTF8);
            if (!string.Equals(reader.ReadToEnd().Trim(), token, StringComparison.Ordinal)) return false;
            int delete = 1;
            return SetFileInformationByHandle(handle, dispositionInfo, ref delete, sizeof(int));
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException
            or System.Security.SecurityException or NotSupportedException or ArgumentException)
        {
            return false;
        }
    }

    internal static string OpenUrl(string baseUrl, string token) =>
        baseUrl + "#" + HashParameter + "=" + Uri.EscapeDataString(token);
}
