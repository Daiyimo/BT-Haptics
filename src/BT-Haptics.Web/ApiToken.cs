// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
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
            File.Move(temporary, fullPath, overwrite: true);
        }
        finally
        {
            try { File.Delete(temporary); }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException) { }
        }
    }

    // Best effort during shutdown: remove the file only while it still belongs to this process.
    internal static bool DeleteIfOwned(string path, string token)
    {
        if (string.IsNullOrEmpty(path) || string.IsNullOrEmpty(token)) return false;
        try
        {
            string fullPath = Path.GetFullPath(path);
            if (!File.Exists(fullPath)) return false;
            string saved = File.ReadAllText(fullPath, Encoding.UTF8).Trim();
            if (!string.Equals(saved, token, StringComparison.Ordinal)) return false;
            File.Delete(fullPath);
            return !File.Exists(fullPath);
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
