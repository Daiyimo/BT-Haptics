// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using Microsoft.AspNetCore.Http;

namespace BT_Haptics.Web.Tests;

public sealed class WebApiRequestBoundaryTests
{
    private static HttpContext Context(string method, string? origin = null, string? requestMarker = null,
        string? contentType = null)
    {
        DefaultHttpContext context = new();
        context.Request.Method = method;
        context.Request.Host = new HostString("127.0.0.1:18821");
        if (origin is not null) context.Request.Headers.Origin = origin;
        if (requestMarker is not null) context.Request.Headers["X-BT-Haptics-Request"] = requestMarker;
        context.Request.ContentType = contentType;
        return context;
    }

    [Theory]
    [InlineData("127.0.0.1:18821", (string?)null)]
    [InlineData("localhost:18821", "http://localhost:18821")]
    public void AllowsLoopbackHostAndMatchingOrigin(string host, string? origin)
    {
        HttpContext context = Context("GET", origin);
        context.Request.Host = new HostString(host);

        Assert.True(WebApi.AllowedHost(context, 18821));
    }

    [Theory]
    [InlineData("example.com:18821", (string?)null)]
    [InlineData("127.0.0.1:3000", (string?)null)]
    [InlineData("127.0.0.1:18821", "http://evil.example")]
    public void RejectsRemoteHostWrongPortAndForeignOrigin(string host, string? origin)
    {
        HttpContext context = Context("GET", origin);
        context.Request.Host = new HostString(host);

        Assert.False(WebApi.AllowedHost(context, 18821));
    }

    [Theory]
    [InlineData("GET", null, null, true)]
    [InlineData("HEAD", null, null, true)]
    [InlineData("POST", "1", "application/json", true)]
    [InlineData("POST", "1", "application/json; charset=utf-8", true)]
    [InlineData("POST", "1", "application/json-invalid", false)]
    [InlineData("POST", null, "application/json", false)]
    [InlineData("POST", "1", "text/plain", false)]
    public void RequiresMarkerAndJsonForMutations(string method, string? marker, string? contentType, bool expected)
    {
        Assert.Equal(expected, WebApi.AllowedMutation(Context(method, requestMarker: marker, contentType: contentType)));
    }
}
