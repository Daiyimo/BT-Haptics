// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using Microsoft.AspNetCore.Http;

namespace BT_Haptics.Web.Tests;

public sealed class ApiErrorHandlingTests
{
    [Fact]
    public void MapsExpectedDomainErrorsToStatusCodes()
    {
        Assert.Equal(412, ApiErrorHandling.StatusCode(new ConfigurationConflictException()));
        Assert.Equal(404, ApiErrorHandling.StatusCode(new KeyNotFoundException("missing")));
        Assert.Equal(409, ApiErrorHandling.StatusCode(new InvalidOperationException("busy")));
        Assert.Equal(503, ApiErrorHandling.StatusCode(new UnauthorizedAccessException("denied")));
        Assert.Equal(400, ApiErrorHandling.StatusCode(new ArgumentException("invalid")));
    }

    [Fact]
    public void DoesNotLeakJsonParserDetails()
    {
        Assert.True(ApiErrorHandling.ShouldHandle(new System.Text.Json.JsonException("secret path")));
        Assert.Equal("无法读取 JSON 配置。", ApiErrorHandling.Message(new System.Text.Json.JsonException("secret path")));
    }

    [Fact]
    public void DoesNotConvertUnexpectedExceptionsIntoClientErrors()
    {
        Assert.True(ApiErrorHandling.ShouldHandle(new InvalidDataException("handled")));
        Assert.False(ApiErrorHandling.ShouldHandle(new OutOfMemoryException()));
    }
}
