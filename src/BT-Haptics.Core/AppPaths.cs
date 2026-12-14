// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Text;
using System.Text.Json;

namespace KP70Studio.Core;

public static class AppPaths
{
    public static string ProfileDirectory { get; } = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        EngineResources.PublicBuild ? "BT-Haptics-Public" : "BT-Haptics");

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

    public static T? Read<T>(string path)
    {
        try
        {
            return JsonSerializer.Deserialize<T>(File.ReadAllText(path), Options);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or JsonException)
        {
            return default;
        }
    }

    public static void Write<T>(string path, T value)
    {
        string fullPath = Path.GetFullPath(path);
        string directory = Path.GetDirectoryName(fullPath)!;
        Directory.CreateDirectory(directory);
        string temporary = Path.Combine(directory, Guid.NewGuid().ToString("N") + ".tmp");
        try
        {
            File.WriteAllText(temporary, JsonSerializer.Serialize(value, Options), new UTF8Encoding(false));
            File.Move(temporary, fullPath, overwrite: true);
        }
        finally
        {
            File.Delete(temporary);
        }
    }
}
