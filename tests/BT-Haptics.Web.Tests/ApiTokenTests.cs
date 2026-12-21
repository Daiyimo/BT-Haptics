// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Text;

namespace BT_Haptics.Web.Tests;

public sealed class ApiTokenTests
{
    [Fact]
    public void CreatesLowercaseHexTokenWithExpectedEntropy()
    {
        string first = ApiToken.Create();
        string second = ApiToken.Create();

        Assert.Equal(48, first.Length);
        Assert.Matches("^[0-9a-f]{48}$", first);
        Assert.NotEqual(first, second);
    }

    [Fact]
    public void WritesTokenAsUtf8WithoutBomOrNewline()
    {
        var dir = Directory.CreateTempSubdirectory("bth-token-");
        try
        {
            string path = Path.Combine(dir.FullName, "nested", ApiToken.FileName);
            string token = ApiToken.Create();
            ApiToken.Write(path, token);

            byte[] bytes = File.ReadAllBytes(path);
            Assert.Equal(Encoding.UTF8.GetBytes(token), bytes);
            Assert.False(bytes.Length > 2 && bytes[0] == 0xEF && bytes[1] == 0xBB && bytes[2] == 0xBF);
            Assert.DoesNotContain((byte)'\n', bytes);
            Assert.DoesNotContain((byte)'\r', bytes);
            Assert.Equal(token, File.ReadAllText(path, Encoding.UTF8).Trim());
            Assert.Equal(Path.GetFullPath(path), Path.Combine(Path.GetFullPath(dir.FullName), "nested", ApiToken.FileName));
        }
        finally { dir.Delete(true); }
    }

    [Fact]
    public void OverwritesPreviousTokenOnEveryStart()
    {
        var dir = Directory.CreateTempSubdirectory("bth-token-");
        try
        {
            string path = Path.Combine(dir.FullName, ApiToken.FileName);
            ApiToken.Write(path, "first-token");
            ApiToken.Write(path, "second-token");
            Assert.Equal("second-token", File.ReadAllText(path));
        }
        finally { dir.Delete(true); }
    }

    [Fact]
    public void DeletesOnlyTheTokenWrittenByThisProcess()
    {
        var dir = Directory.CreateTempSubdirectory("bth-token-");
        try
        {
            string path = Path.Combine(dir.FullName, ApiToken.FileName);
            string token = ApiToken.Create();
            ApiToken.Write(path, token);
            Assert.False(ApiToken.DeleteIfOwned(path, token + "x"));
            Assert.True(File.Exists(path));
            Assert.False(ApiToken.DeleteIfOwned(path, ""));
            Assert.True(ApiToken.DeleteIfOwned(path, token));
            Assert.False(File.Exists(path));
            Assert.False(ApiToken.DeleteIfOwned(path, token));

            // A token file rewritten with a trailing newline still trims to the same value.
            File.WriteAllText(path, token + "\n", new UTF8Encoding(false));
            Assert.True(ApiToken.DeleteIfOwned(path, token));
            Assert.False(File.Exists(path));
        }
        finally { dir.Delete(true); }
    }

    [Fact]
    public async Task ReplacementWaitsForAnOpenTokenHandle()
    {
        var dir = Directory.CreateTempSubdirectory();
        try
        {
            var path = Path.Combine(dir.FullName, ApiToken.FileName);
            ApiToken.Write(path, "old");
            Task write;
            using (var reader = File.Open(path, FileMode.Open, FileAccess.Read, FileShare.Read))
            {
                write = Task.Run(() => ApiToken.Write(path, "new"));
                using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(5));
                while (!write.IsCompleted && !dir.EnumerateFiles(".api-token.*.tmp").Any())
                    await Task.Delay(5, timeout.Token);
                await Task.Delay(30, timeout.Token);
                Assert.Equal("old", File.ReadAllText(path));
            }
            await write;
            Assert.Equal("new", File.ReadAllText(path));
            Assert.Empty(dir.EnumerateFiles(".api-token.*.tmp"));
        }
        finally { dir.Delete(true); }
    }

    [Fact]
    public async Task ConcurrentReplacementSurvivesCleanup()
    {
        var dir = Directory.CreateTempSubdirectory();
        try
        {
            var path = Path.Combine(dir.FullName, ApiToken.FileName);
            for (int i = 0; i < 40; i++)
            {
                ApiToken.Write(path, "old");
                await Task.WhenAll(Task.Run(() => ApiToken.DeleteIfOwned(path, "old")),
                    Task.Run(() => ApiToken.Write(path, "new")));
                Assert.Equal("new", File.ReadAllText(path));
            }
        }
        finally { dir.Delete(true); }
    }

    [Fact]
    public void BuildsFragmentUrlWithEscapedToken()
    {
        string baseUrl = "http://127.0.0.1:18821/release/";
        string token = ApiToken.Create();

        Assert.Equal(baseUrl + "#bth-token=" + token, ApiToken.OpenUrl(baseUrl, token));
        Assert.Equal("http://127.0.0.1:18821/bridge-lab/#bth-token=a%2Bb",
            ApiToken.OpenUrl("http://127.0.0.1:18821/bridge-lab/", "a+b"));
    }
}
