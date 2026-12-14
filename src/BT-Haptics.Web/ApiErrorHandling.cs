// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.ComponentModel;
using System.Security;
using System.Text.Json;
using KP70Studio.Core;

namespace KP70Studio.Web;

internal static class ApiErrorHandling
{
    public static bool ShouldHandle(Exception error) =>
        error is ArgumentException or InvalidDataException or JsonException or KeyNotFoundException
            or InvalidOperationException or IOException or UnauthorizedAccessException or SecurityException
            or Win32Exception or TimeoutException;

    public static int StatusCode(Exception error) => error switch
    {
        ConfigurationConflictException => StatusCodes.Status412PreconditionFailed,
        KeyNotFoundException => StatusCodes.Status404NotFound,
        InvalidOperationException or TimeoutException => StatusCodes.Status409Conflict,
        IOException or UnauthorizedAccessException or SecurityException or Win32Exception => StatusCodes.Status503ServiceUnavailable,
        _ => StatusCodes.Status400BadRequest
    };

    public static string Message(Exception error) =>
        error is JsonException ? "无法读取 JSON 配置。" : error.Message;
}
