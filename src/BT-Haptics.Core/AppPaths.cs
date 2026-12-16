// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Text;
using System.Text.Json;

namespace KP70Studio.Core;

public static class AppPaths
{
    // Keep test launches and their extracted workers separate from the player's data.
    public static string ProfileDirectory { get; } =
        Environment.GetEnvironmentVariable("BT_HAPTICS_DATA_DIR") is { } path && Path.IsPathFullyQualified(path)
            ? Path.GetFullPath(path)
            : Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "BT-Haptics-Public");

    public static string LogDirectory => Path.Combine(ProfileDirectory, "logs");

    public static string OptionsPath => Path.Combine(ProfileDirectory, "app-options.json");

    public static string ProfilePath(string pid) => Path.Combine(ProfileDirectory, pid + ".json");

    public static string PresetsPath(string pid) => Path.Combine(ProfileDirectory, pid + ".presets.json");

    public static string DualSensePath(string pid) => Path.Combine(ProfileDirectory, pid + ".dualsense.json");

    public static string RuntimeConfigPath
    {
        get
        {
            string executableDirectory = Path.GetDirectoryName(Environment.ProcessPath!)
                ?? AppContext.BaseDirectory;
            return Path.Combine(executableDirectory, "BT-Haptics.ini");
        }
    }

    public static RuntimeConfig LoadRuntimeConfig(string? executablePath = null)
    {
        string path = executablePath is null ? RuntimeConfigPath : Path.Combine(executablePath, "BT-Haptics.ini");
        if (!File.Exists(path)) return new RuntimeConfig();
        RuntimeConfig config = new();
        foreach (string raw in File.ReadAllLines(path))
        {
            string line = raw.Trim();
            if (line.Length == 0 || line.StartsWith('[') || line.StartsWith(';') || line.StartsWith('#')) continue;
            int separator = line.IndexOf('=');
            if (separator <= 0) continue;
            string key = line[..separator].Trim();
            string value = line[(separator + 1)..].Trim();
            if (key.Equals("Port", StringComparison.OrdinalIgnoreCase)
                && int.TryParse(value, out int port)
                && port is >= 1024 and <= 65535)
            {
                config = config with { Port = port };
            }
        }
        return config;
    }
}

public sealed record RuntimeConfig(int Port = 18821);

public static class JsonStore
{
    private static readonly JsonSerializerOptions Options = new()
    {
        PropertyNameCaseInsensitive = true,
        WriteIndented = true
    };

    // Only configuration I/O takes this lock. No audio or HID loop reads files.
    private static readonly object Gate = new();
    private const long MaxConfigurationLogBytes = 256 * 1024;
    private static volatile string? warning;
    private static string? warningPath;
    public static string? LastWarning => warning;

    private static void Warn(string path, string message)
    {
        string fullPath = Path.GetFullPath(path);
        warning = $"{Path.GetFileName(path)}：{message}";
        warningPath = fullPath;
        try
        {
            string logPath = Path.Combine(Path.GetDirectoryName(fullPath)!, "configuration.log");
            FileInfo log = new(logPath);
            if (log.Exists && log.Length >= MaxConfigurationLogBytes)
                File.Move(logPath, logPath + ".1", overwrite: true);
            File.AppendAllText(logPath, $"{DateTimeOffset.Now:O} {warning}{Environment.NewLine}");
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
    }

    internal static void ClearWarning(string path)
    {
        lock (Gate)
        {
            if (warningPath is null || !string.Equals(warningPath, Path.GetFullPath(path), StringComparison.OrdinalIgnoreCase))
                return;
            warning = null;
            warningPath = null;
        }
    }

    private static T? Load<T>(string path)
    {
        for (int attempt = 0; ; attempt++)
        {
            try
            {
                return JsonSerializer.Deserialize<T>(File.ReadAllText(path), Options)
                    ?? throw new JsonException("Empty configuration");
            }
            catch (FileNotFoundException) { return default; }
            catch (DirectoryNotFoundException) { return default; }
            catch (IOException) when (attempt < 2) { Thread.Sleep(40); }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                Warn(path, "暂时无法读取，已保留原文件。请检查占用和访问权限后重试。");
                throw new IOException(warning, e);
            }
        }
    }

    public static T? Read<T>(string path)
    {
        lock (Gate)
        {
            try { return Load<T>(path); }
            catch (JsonException)
            {
                // A failed read of the backup must leave the original untouched.
                T? backup = ReadBackup<T>(path);
                string bad = path + $".{DateTime.UtcNow:yyyyMMddHHmmssfff}-{Guid.NewGuid():N}.corrupt";
                if (backup is null) File.Move(path, bad);
                else Replace(path, backup, bad);
                Warn(path, $"损坏文件已保存在 {Path.GetFileName(bad)}。" +
                    (backup is null ? "没有可用备份，已载入默认值。" : "已自动恢复上一次保存的配置。"));
                return backup;
            }
        }
    }

    internal static T? ReadBackup<T>(string path)
    {
        lock (Gate)
        {
            try { return Load<T>(path + ".bak"); }
            catch (JsonException) { return default; }
        }
    }

    public static void Write<T>(string path, T value)
    {
        lock (Gate)
        {
            // Refuse to overwrite unreadable files, including direct writes without a prior GET.
            try { _ = Load<T>(path); }
            catch (JsonException e) { throw new InvalidDataException("原配置损坏，请先重新加载并核对恢复结果。", e); }
            Replace(path, value, path + ".bak");
            ClearWarning(path);
        }
    }

    private static void Replace<T>(string path, T value, string backup)
    {
        string fullPath = Path.GetFullPath(path);
        string directory = Path.GetDirectoryName(fullPath)!;
        Directory.CreateDirectory(directory);
        string temporary = Path.Combine(directory, Guid.NewGuid().ToString("N") + ".tmp");
        try
        {
            File.WriteAllText(temporary, JsonSerializer.Serialize(value, Options), new UTF8Encoding(false));
            if (File.Exists(fullPath)) File.Replace(temporary, fullPath, backup);
            else File.Move(temporary, fullPath);
        }
        finally { File.Delete(temporary); }
    }
}
