// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
namespace BT_Haptics.Web.Tests;

public sealed class BridgeLabPageTests
{
    [Fact]
    public void InlineScriptReadsTokenFromStorageOrHashAndSendsItToApi()
    {
        const string page = BridgeLab.Page;

        Assert.Contains("const tokenKey = \"bth-api-token\", tokenHint = \"请从托盘菜单重新打开配置页面\"", page);
        Assert.Contains("sessionStorage.getItem(tokenKey)", page);
        Assert.Contains("sessionStorage.setItem(tokenKey, fromHash)", page);
        Assert.Contains("bth-token=", page);
        Assert.Contains("history.replaceState", page);
        Assert.Contains("\"X-BT-Haptics-Token\": token", page);
        Assert.Contains("headers:authHeaders", page);
        Assert.Contains("\"X-BT-Haptics-Request\":\"1\", ...authHeaders", page);
        Assert.Contains("if (!token) { start.disabled = true; stop.disabled = true; status.textContent = tokenHint; }", page);
        Assert.Contains("<script nonce=\"{{nonce}}\">", page);
        Assert.Contains("<style nonce=\"{{nonce}}\">", page);
        Assert.DoesNotContain("unsafe-inline", page);
    }

    [Fact]
    public void PollAndPostBothUseTheTokenHeaders()
    {
        const string page = BridgeLab.Page;

        Assert.Contains("fetch(\"/api/session\", {cache:\"no-store\", headers:authHeaders})", page);
        Assert.Contains("fetch(path, {method:\"POST\", headers:{\"Content-Type\":\"application/json\",\"X-BT-Haptics-Request\":\"1\", ...authHeaders}", page);
        Assert.Contains("if (!token || busy) return;", page);
        Assert.Contains("if (busy || !token) return;", page);
    }
}
