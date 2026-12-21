// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.Text;
using System.Text.Json;
using System.Security.Cryptography;
using KP70Studio.Core;
using Microsoft.AspNetCore.Builder;
using Microsoft.AspNetCore.Http;
using Microsoft.AspNetCore.Routing;
using Microsoft.Extensions.DependencyInjection;

namespace KP70Studio.Web;

public static class WebApi
{
    internal const int MaxPresetBytes = 2 * 1024 * 1024;
    internal const string InvalidTokenMessage = "缺少或无效的本地访问令牌，请从托盘菜单重新打开配置页面。";
    private static int pageVisits;
    internal static int PageVisits => Volatile.Read(ref pageVisits);

    public static void Configure(WebApplication app, int port, string apiToken, string? loopbackTool = null, bool nativePreview = false, bool isolated = false, bool cyclePort = false)
    {
        app.Use(async (context, next) =>
        {
            var headers = context.Response.Headers;
            headers["X-Content-Type-Options"] = "nosniff";
            headers["Referrer-Policy"] = "no-referrer";
            headers["X-Frame-Options"] = "DENY";
            headers["Cross-Origin-Resource-Policy"] = "same-origin";
            headers["Content-Security-Policy"] = ContentPolicy();
            if (context.Request.Path.StartsWithSegments("/api")) headers.CacheControl = "no-store";
            if (!AllowedHost(context, port) || !AllowedMutation(context))
            {
                context.Response.StatusCode = StatusCodes.Status403Forbidden;
                context.Response.ContentType = "application/json; charset=utf-8";
                await context.Response.WriteAsync("{\"error\":\"请求来源不受支持\"}");
                return;
            }
            if (RequiresToken(context) && !AllowedToken(context, apiToken))
            {
                context.Response.StatusCode = StatusCodes.Status401Unauthorized;
                context.Response.ContentType = "application/json; charset=utf-8";
                await context.Response.WriteAsync("{\"error\":\"" + InvalidTokenMessage + "\"}");
                return;
            }
            try
            {
                await next();
                if (context.Response.StatusCode == 200 && context.Response.ContentType?.StartsWith("text/html", StringComparison.Ordinal) == true)
                    Interlocked.Increment(ref pageVisits);
            }
            catch (Exception error) when (!context.Response.HasStarted && context.Request.Path.StartsWithSegments("/api")
                && ApiErrorHandling.ShouldHandle(error))
            {
                context.Response.StatusCode = ApiErrorHandling.StatusCode(error);
                await context.Response.WriteAsJsonAsync(new { error = ApiErrorHandling.Message(error) });
            }
        });

        if (cyclePort && !isolated || isolated && !nativePreview || nativePreview && loopbackTool is null)
            throw new ArgumentException("桥接启动配置无效。");
        if (loopbackTool is not null)
        {
            if (!EngineResources.BridgeLabEnabled) throw new ArgumentException("公开版不含实验桥接入口。");
            loopbackTool = HapticSession.ValidateBridgeLoopbackPath(loopbackTool);
            if (!nativePreview) BridgeLab.Map(app, loopbackTool);
        }
        app.MapGet("/", (HttpContext ctx) => ServeIndex(ctx, nativePreview, isolated, cyclePort));
        app.MapGet("/release/", (HttpContext ctx) => ServeIndex(ctx, nativePreview, isolated, cyclePort));
        app.MapGet("/styles.css", ServeStyles);
        app.MapGet("/app.js", ServeScript);
        app.MapGet("/token.js", (HttpContext context) => WriteResource(context, "token.js", "text/javascript; charset=utf-8"));
        app.MapGet("/state.js", (HttpContext context) => WriteResource(context, "state.js", "text/javascript; charset=utf-8"));
        app.MapGet("/api.js", (HttpContext context) => WriteResource(context, "api.js", "text/javascript; charset=utf-8"));
        app.MapGet("/routing.js", (HttpContext context) => WriteResource(context, "routing.js", "text/javascript; charset=utf-8"));
        app.MapGet("/workspace.js", (HttpContext context) => WriteResource(context, "workspace.js", "text/javascript; charset=utf-8"));
        app.MapGet("/profile.js", (HttpContext context) => WriteResource(context, "profile.js", "text/javascript; charset=utf-8"));
        app.MapGet("/presets.js", (HttpContext context) => WriteResource(context, "presets.js", "text/javascript; charset=utf-8"));
        app.MapGet("/dualsense.js", (HttpContext context) => WriteResource(context, "dualsense.js", "text/javascript; charset=utf-8"));
        app.MapGet("/events.js", (HttpContext context) => WriteResource(context, "events.js", "text/javascript; charset=utf-8"));
        app.MapGet("/gamepad-model.js", (HttpContext context) => WriteResource(context, "gamepad-model.js", "text/javascript; charset=utf-8"));
        app.MapGet("/gamepad-monitor.js", (HttpContext context) => WriteResource(context, "gamepad-monitor.js", "text/javascript; charset=utf-8"));
        app.MapGet("/effect-rack.js", (HttpContext context) => WriteResource(context, "effect-rack.js", "text/javascript; charset=utf-8"));
        app.MapGet("/stick-tuning.js", (HttpContext context) => WriteResource(context, "stick-tuning.js", "text/javascript; charset=utf-8"));
        app.MapGet("/trigger-tuning.js", (HttpContext context) => WriteResource(context, "trigger-tuning.js", "text/javascript; charset=utf-8"));
        app.MapGet("/game-levels.js", (HttpContext context) => WriteResource(context, "game-levels.js", "text/javascript; charset=utf-8"));
        app.MapGet("/public-game-levels.js", (HttpContext context) => WriteResource(context, "public-game-levels.js", "text/javascript; charset=utf-8"));
        app.MapGet("/game-library.js", (HttpContext context) => WriteResource(context, "game-library.js", "text/javascript; charset=utf-8"));
        app.MapGet("/ui.js", (HttpContext context) => WriteResource(context, "ui.js", "text/javascript; charset=utf-8"));
        app.MapGet("/channels.js", (HttpContext context) => WriteResource(context, "channels.js", "text/javascript; charset=utf-8"));
        app.MapGet("/audio-controls.js", (HttpContext context) => WriteResource(context, "audio-controls.js", "text/javascript; charset=utf-8"));
        app.MapGet("/session-view.js", (HttpContext context) => WriteResource(context, "session-view.js", "text/javascript; charset=utf-8"));
        app.MapGet("/game-presets.js", (HttpContext context) => WriteResource(context, "game-presets.js", "text/javascript; charset=utf-8"));
        app.MapGet("/six-channel-preview.js", (HttpContext context) => WriteResource(context, "six-channel-preview.js", "text/javascript; charset=utf-8"));
        app.MapGet("/favicon.svg", ServeFavicon);
        foreach (string path in new[] { "/app-icon.ico", "/favicon.ico" })
            app.MapGet(path, (HttpContext context) =>
            {
                context.Response.Headers.CacheControl = "no-cache";
                return Results.Stream(Launcher.OpenIconStream(), "image/x-icon");
            });
#if LOCAL_ART
        app.MapGet("/device-kp70c.jpg", (HttpContext context) => WriteResource(context, "device-kp70c.jpg", "image/jpeg"));
#endif
        app.MapGet("/pad/{pid}", (string pid) => ControllerArt.Render(pid));
        app.MapGet("/pad/{pid}.svg", (string pid) => ControllerArt.Render(pid, photo: false));
        app.MapGet("/kunpeng706d.png", (HttpContext context) => WriteResource(context, "kunpeng706d.png", "image/png"));
        // The original PS5 test page and older clients refer to this art by either name.
        foreach (string path in new[] { "/ps5.png", "/ds5.png" })
            app.MapGet(path, (HttpContext context) => WriteResource(context, "ds5.png", "image/png"));

        app.MapGet("/api/health", () => Results.Ok(new { ok = true }));
        app.MapGet("/api/status", (StudioService studio) => Results.Ok(studio.GetRuntimeStatus(port, LauncherIdentity.Version, LauncherIdentity.Build)));
        app.MapPost("/api/audio/preview", async (StudioService studio, PreviewRequest request, CancellationToken token) =>
            Results.Ok(await studio.PreviewAsync(request, token)));
        app.MapPost("/api/audio/replay", async (StudioService studio, ReplayRequest request, CancellationToken token) =>
            Results.Ok(new { csv = await studio.ReplayAsync(request, token) }));
        app.MapGet("/api/audio/default-playback", async (StudioService studio, CancellationToken token) =>
            Results.Ok(new { name = await studio.GetDefaultPlaybackNameAsync(token) }));
        app.MapGet("/api/audio/processes", async (StudioService studio, CancellationToken token) =>
            Results.Ok(await studio.GetAudioProcessesAsync(token)));
        app.MapGet("/api/audio/render-formats", async (StudioService studio, CancellationToken token) =>
            Results.Ok(await studio.GetRenderFormatsAsync(token)));
        app.MapGet("/api/devices", async (StudioService studio, bool? details, CancellationToken cancellationToken) =>
        {
            var scan = await studio.InspectDevicesAsync(cancellationToken, forDisplay: true);
            return details == true ? Results.Ok(scan) : Results.Ok(scan.Devices);
        });
        app.MapGet("/api/devices/{pid}/serial", (StudioService studio, string pid, HttpContext context) =>
        {
            context.Response.Headers.CacheControl = "no-store";
            return Results.Ok(new { serial = studio.GetSerial(pid) });
        });
        app.MapGet("/api/devices/{pid}/profile", (StudioService studio, string pid, HttpContext context) =>
            VersionedResponse(context, studio.GetProfile(pid)));
        app.MapGet("/api/devices/{pid}/backup/{mode}", (StudioService studio, string pid, string mode) =>
            Results.Ok(studio.GetBackup(pid, mode)));
        app.MapGet("/api/devices/{pid}/defaults", (StudioService studio, string pid) =>
            Results.Ok(new { profile = ProfileStore.DefaultProfile(studio.RequireDevice(pid)), dualSense = ProfileStore.DefaultDualSense() }));
        app.MapPut("/api/devices/{pid}/profile", (StudioService studio, string pid, string? deviceId, Guid? sessionId, Profile profile, HttpContext context) =>
        {
            string expectedTag = context.Request.Headers.IfMatch.ToString();
            if (string.IsNullOrWhiteSpace(expectedTag)) return MissingProfileVersion();
            return VersionedResponse(context, studio.SaveProfile(pid, profile, expectedTag, deviceId, sessionId));
        });

        app.MapGet("/api/devices/{pid}/presets", (StudioService studio, string pid, HttpContext context) =>
            VersionedResponse(context, studio.GetPresets(pid)));
        app.MapPut("/api/devices/{pid}/presets", (StudioService studio, string pid, List<NamedPreset> presets, HttpContext context) =>
        {
            string expectedTag = context.Request.Headers.IfMatch.ToString();
            if (string.IsNullOrWhiteSpace(expectedTag))
                return Results.Json(new { error = "请先读取最新的预设列表再修改。" }, statusCode: StatusCodes.Status428PreconditionRequired);
            List<NamedPreset>? saved = studio.SavePresets(pid, presets, expectedTag);
            return saved is null
                ? Results.Json(new { error = "预设已在其他窗口更新，请核对最新列表后重试。" }, statusCode: StatusCodes.Status412PreconditionFailed)
                : VersionedResponse(context, saved);
        });
        app.MapPost("/api/devices/{pid}/presets/import", async (StudioService studio, string pid, HttpContext context) =>
        {
            string expectedTag = context.Request.Headers.IfMatch.ToString();
            if (string.IsNullOrWhiteSpace(expectedTag)) return MissingProfileVersion();
            string json = await ReadPresetFileAsync(context.Request, context.RequestAborted);
            PresetImportResult imported = studio.ImportPresets(pid, json, expectedTag);
            return VersionedResponse(context, imported.Presets, imported);
        });
        app.MapGet("/api/devices/{pid}/presets/export", (StudioService studio, string pid) =>
        {
            DeviceInfo device = studio.RequireDevice(pid);
            PresetPack pack = new(1, device.Name, device.ModelCode, device.Pid, studio.GetPresets(pid));
            byte[] payload = Encoding.UTF8.GetBytes(JsonSerializer.Serialize(pack));
            return Results.File(payload, "application/json", $"{device.ModelCode ?? device.Pid}-{device.Pid}-预设.json");
        });

        app.MapGet("/api/devices/{pid}/dualsense", (StudioService studio, string pid, HttpContext context) =>
            VersionedResponse(context, studio.GetDualSense(pid)));
        app.MapPut("/api/devices/{pid}/dualsense", (StudioService studio, string pid, string? deviceId, DualSenseProfile profile, HttpContext context) =>
        {
            string expectedTag = context.Request.Headers.IfMatch.ToString();
            if (string.IsNullOrWhiteSpace(expectedTag)) return MissingProfileVersion();
            return VersionedResponse(context, studio.SaveDualSense(pid, profile, expectedTag, deviceId));
        });

        app.MapGet("/api/session", (StudioService studio) => Results.Ok(studio.Session.GetStatus()));
        app.MapPost("/api/test/motor", async (StudioService studio, MotorTestRequest request) =>
        {
            await studio.TestMotorAsync(request.Pid, request.DeviceId, request.Channel);
            return Results.Ok(new { ok = true, message = "测试指令已完成，请以实际手感确认通道。" });
        });
        app.MapPost("/api/session/start", async (StudioService studio, StartSessionRequest request, HttpContext context) =>
        {
            if (request.Mode is not ("audio" or "dualsense"))
                return Results.BadRequest(new { error = "运行模式无效。" });
            if (request.IsolatePhysical && request.Mode != "dualsense")
                return Results.BadRequest(new { error = "只有 DualSense 兼容支持实体手柄隔离。" });
            if (request.Mode == "dualsense" && !nativePreview)
                return Results.BadRequest(new { error = "当前启动方式未开启 DualSense 桥接。" });
            if (string.IsNullOrWhiteSpace(request.Pid) || string.IsNullOrWhiteSpace(request.DeviceId))
                return Results.BadRequest(new { error = "请重新选择要启动的手柄。" });
            string expectedTag = context.Request.Headers.IfMatch.ToString();
            if (string.IsNullOrWhiteSpace(expectedTag)) return MissingProfileVersion();
            if (request.Mode == "dualsense")
            {
                await studio.StartBridgeLabAsync(loopbackTool!, request.Pid, request.DeviceId, expectedTag,
                    isolated || request.IsolatePhysical, cyclePort);
            }
            else await studio.StartSessionAsync(request.Pid, request.Mode, request.DeviceId, request.AudioProcessId, expectedTag);
            return Results.Ok(studio.Session.GetStatus());
        });
        app.MapPost("/api/session/stop", async (StudioService studio, StopSessionRequest request) =>
        {
            if (request.SessionId is not Guid sessionId || sessionId == Guid.Empty)
                return Results.BadRequest(new { error = "请刷新会话状态后再停止。" });
            await studio.StopSessionAsync(sessionId);
            return Results.Ok(studio.Session.GetStatus());
        });
        app.MapPut("/api/session/playback-gain", (StudioService studio, PlaybackGainRequest request) =>
        {
            if (request.PlaybackRevision is null || request.PlaybackRevision == Guid.Empty)
                throw new ArgumentException("请刷新配置页面后再调节播放增益。");
            studio.SetPlaybackGain(request.Gain, request.PlaybackRevision);
            return Results.Ok(studio.Session.GetStatus());
        });

        app.MapGet("/api/drivers", (StudioService studio) => Results.Ok(studio.Drivers.GetStatus()));
        app.MapGet("/api/test/input/{pid}", (StudioService studio, string pid, string deviceId) =>
            Results.Ok(studio.ReadTestInput(pid, deviceId)));
        app.MapGet("/api/test/buttons/{pid}", async (StudioService studio, string pid, string deviceId, CancellationToken token) =>
            Results.Ok(await studio.ReadNativeButtonsAsync(pid, deviceId, token)));

        app.MapGet("/api/options", (StudioService studio, HttpContext context) => VersionedResponse(context, studio.GetOptions()));
        app.MapPut("/api/options", (StudioService studio, AppOptions options, HttpContext context) =>
        {
            string expectedTag = context.Request.Headers.IfMatch.ToString();
            if (string.IsNullOrWhiteSpace(expectedTag)) return MissingProfileVersion();
            return VersionedResponse(context, studio.SaveOptions(options, expectedTag));
        });
    }

    internal static async Task<string> ReadPresetFileAsync(HttpRequest request, CancellationToken token)
    {
        // Count bytes on the stream even when the browser supplies no Content-Length.
        if (request.ContentLength > MaxPresetBytes) throw new InvalidDataException("预设文件不能超过 2 MB。");
        using var content = new MemoryStream();
        byte[] buffer = new byte[16384];
        while (true)
        {
            int remaining = MaxPresetBytes - (int)content.Length;
            int read = await request.Body.ReadAsync(buffer.AsMemory(0, Math.Min(buffer.Length, remaining + 1)), token);
            if (read == 0) break;
            if (read > remaining) throw new InvalidDataException("预设文件不能超过 2 MB。");
            content.Write(buffer, 0, read);
        }
        content.Position = 0;
        using var reader = new StreamReader(content, Encoding.UTF8);
        return await reader.ReadToEndAsync(token);
    }

    private static IResult MissingProfileVersion() =>
        Results.Json(new { error = "请先读取最新配置再保存。" }, statusCode: StatusCodes.Status428PreconditionRequired);

    private static IResult VersionedResponse<T>(HttpContext context, T value, object? body = null)
    {
        context.Response.Headers.ETag = ProfileStore.GetETag(value);
        context.Response.Headers.CacheControl = "no-store";
        return Results.Ok(body ?? (object?)value);
    }

    internal static string ContentPolicy(string? nonce = null)
    {
        string inline = nonce is null ? "" : $" 'nonce-{nonce}'";
        return $"default-src 'none'; script-src 'self'{inline}; style-src 'self'{inline}; " +
            "img-src 'self'; font-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";
    }

    internal static bool AllowedHost(HttpContext context, int port)
    {
        HostString host = context.Request.Host;
        bool hostAllowed = string.Equals(host.Host, "127.0.0.1", StringComparison.OrdinalIgnoreCase)
            || string.Equals(host.Host, "localhost", StringComparison.OrdinalIgnoreCase);
        bool portAllowed = host.Port is null || host.Port == port;
        if (!hostAllowed || !portAllowed) return false;
        if (context.Request.Headers.TryGetValue("Origin", out var origin))
        {
            string value = origin.ToString();
            bool originAllowed = value == $"http://127.0.0.1:{port}" || value == $"http://localhost:{port}";
            if (!originAllowed) return false;
        }
        return true;
    }

    // Static pages, scripts and images stay anonymous; every API route except the health probe needs the token.
    internal static bool RequiresToken(HttpContext context)
    {
        PathString path = context.Request.Path;
        if (!path.StartsWithSegments("/api")) return false;
        return !string.Equals(path.Value, "/api/health", StringComparison.OrdinalIgnoreCase);
    }

    internal static bool AllowedToken(HttpContext context, string expected)
    {
        if (string.IsNullOrEmpty(expected)) return false;
        string supplied = context.Request.Headers[ApiToken.HeaderName].ToString();
        if (supplied.Length != expected.Length) return false;
        return CryptographicOperations.FixedTimeEquals(Encoding.UTF8.GetBytes(supplied), Encoding.UTF8.GetBytes(expected));
    }

    internal static bool AllowedMutation(HttpContext context)
    {
        if (HttpMethods.IsGet(context.Request.Method) || HttpMethods.IsHead(context.Request.Method)
            || HttpMethods.IsOptions(context.Request.Method))
        {
            return true;
        }
        if (context.Request.Headers["X-BT-Haptics-Request"] != "1") return false;
        return System.Net.Http.Headers.MediaTypeHeaderValue.TryParse(context.Request.ContentType, out var type)
            && string.Equals(type.MediaType, "application/json", StringComparison.OrdinalIgnoreCase);
    }

    private static async Task ServeIndex(HttpContext context, bool native, bool isolated, bool cyclePort)
    {
        using Stream resource = typeof(WebApi).Assembly.GetManifestResourceStream("BT-Haptics.Web.wwwroot.index.html")!;
        using var reader = new StreamReader(resource, Encoding.UTF8);
        string mode = cyclePort ? " bridge-native bridge-isolated bridge-cycle" : !native ? "" : isolated ? " bridge-native bridge-isolated" : " bridge-native";
#if LOCAL_ART
        mode += " local-art";
#endif
        string html = (await reader.ReadToEndAsync()).Replace("<html lang=\"zh-CN\">",
            $"<html lang=\"zh-CN\" class=\"public-release{mode}\">", StringComparison.Ordinal);

        context.Response.ContentType = "text/html; charset=utf-8";
        context.Response.Headers.CacheControl = "no-store";
        await context.Response.WriteAsync(html);
    }

    private static async Task ServeStyles(HttpContext context) =>
        await WriteResource(context, "styles.css", "text/css; charset=utf-8");

    private static async Task ServeScript(HttpContext context) =>
        await WriteResource(context, "app.js", "text/javascript; charset=utf-8");

    private static async Task ServeFavicon(HttpContext context) =>
#if LOCAL_ART
        await WriteResource(context, "favicon.svg", "image/svg+xml");
#else
        await WriteResource(context, "public-pad.svg", "image/svg+xml");
#endif

    private static async Task WriteResource(HttpContext context, string name, string contentType)
    {
        if (name == "game-levels.js") name = "public-game-levels.js";
        using Stream? resource = typeof(WebApi).Assembly.GetManifestResourceStream($"BT-Haptics.Web.wwwroot.{name}");
        if (resource is null)
        {
            context.Response.StatusCode = StatusCodes.Status404NotFound;
            await context.Response.WriteAsync("Not found");
            return;
        }
        context.Response.ContentType = contentType;
        context.Response.Headers.CacheControl = "no-store";
        await resource.CopyToAsync(context.Response.Body);
    }
}

public sealed record PlaybackGainRequest(int Gain, Guid? PlaybackRevision);
public sealed record StopSessionRequest(Guid? SessionId);
