using System.Text;
using System.Text.Json;
using KP70Studio.Core;
using Microsoft.AspNetCore.Builder;
using Microsoft.AspNetCore.Http;
using Microsoft.AspNetCore.Routing;
using Microsoft.Extensions.DependencyInjection;

namespace KP70Studio.Web;

public static class WebApi
{
    public static void Configure(WebApplication app, int port)
    {
        app.Use(async (context, next) =>
        {
            if (!AllowedHost(context, port) || !AllowedMutation(context))
            {
                context.Response.StatusCode = StatusCodes.Status403Forbidden;
                context.Response.ContentType = "application/json; charset=utf-8";
                await context.Response.WriteAsync("{\"error\":\"请求来源不受支持\"}");
                return;
            }
            try
            {
                await next();
            }
            catch (Exception error) when (!context.Response.HasStarted && context.Request.Path.StartsWithSegments("/api")
                && error is ArgumentException or InvalidDataException or JsonException or KeyNotFoundException or InvalidOperationException)
            {
                context.Response.StatusCode = error switch
                {
                    KeyNotFoundException => StatusCodes.Status404NotFound,
                    InvalidOperationException => StatusCodes.Status409Conflict,
                    _ => StatusCodes.Status400BadRequest
                };
                await context.Response.WriteAsJsonAsync(new { error = error is JsonException ? "无法读取 JSON 配置。" : error.Message });
            }
        });

        app.MapGet("/", ServeIndex);
        app.MapGet("/release/", ServeIndex);
        app.MapGet("/styles.css", ServeStyles);
        app.MapGet("/app.js", ServeScript);
        app.MapGet("/trigger-tuning.js", (HttpContext context) => WriteResource(context, "trigger-tuning.js", "text/javascript; charset=utf-8"));
        app.MapGet("/favicon.svg", ServeFavicon);
        app.MapGet("/device-{name}.jpg", (HttpContext context, string name) =>
            WriteResource(context, $"device-{name}.jpg", "image/jpeg"));

        app.MapGet("/api/health", () => Results.Ok(new { ok = true }));
        app.MapGet("/api/status", (StudioService studio) => Results.Ok(studio.GetRuntimeStatus(port)));
        app.MapGet("/api/devices", async (StudioService studio, CancellationToken cancellationToken) =>
            Results.Ok(await studio.ScanDevicesAsync(cancellationToken)));
        app.MapGet("/api/devices/{pid}/profile", (StudioService studio, string pid) =>
            Results.Ok(studio.GetProfile(pid)));
        app.MapPut("/api/devices/{pid}/profile", (StudioService studio, string pid, Profile profile) =>
        {
            studio.SaveProfile(pid, profile);
            studio.Session.UpdateProfile(pid, profile);
            return Results.Ok(studio.GetProfile(pid));
        });

        app.MapGet("/api/devices/{pid}/presets", (StudioService studio, string pid) =>
            Results.Ok(studio.GetPresets(pid)));
        app.MapPut("/api/devices/{pid}/presets", (StudioService studio, string pid, List<NamedPreset> presets) =>
        {
            studio.SavePresets(pid, presets);
            return Results.Ok(studio.GetPresets(pid));
        });
        app.MapPost("/api/devices/{pid}/presets/import", async (StudioService studio, string pid, HttpContext context) =>
        {
            if (context.Request.ContentLength > 2 * 1024 * 1024)
                return Results.BadRequest(new { error = "预设文件过大。" });
            using StreamReader reader = new(context.Request.Body, Encoding.UTF8);
            string json = await reader.ReadToEndAsync();
            if (json.Length > 2 * 1024 * 1024) return Results.BadRequest(new { error = "预设文件过大。" });
            return Results.Ok(studio.ImportPresets(pid, json));
        });
        app.MapGet("/api/devices/{pid}/presets/export", (StudioService studio, string pid) =>
        {
            DeviceInfo device = studio.RequireDevice(pid);
            PresetPack pack = new(1, device.Name, device.ModelCode, device.Pid, studio.GetPresets(pid));
            byte[] payload = Encoding.UTF8.GetBytes(JsonSerializer.Serialize(pack));
            return Results.File(payload, "application/json", $"{device.ModelCode ?? device.Pid}-{device.Pid}-预设.json");
        });

        app.MapGet("/api/devices/{pid}/dualsense", (StudioService studio, string pid) =>
            Results.Ok(studio.GetDualSense(pid)));
        app.MapPut("/api/devices/{pid}/dualsense", (StudioService studio, string pid, DualSenseProfile profile) =>
        {
            studio.SaveDualSense(pid, profile);
            studio.Session.UpdateDualSense(pid, profile);
            return Results.Ok(studio.GetDualSense(pid));
        });

        app.MapGet("/api/session", (StudioService studio) => Results.Ok(studio.Session.GetStatus()));
        app.MapPost("/api/session/start", async (StudioService studio, StartSessionRequest request) =>
        {
            if (request.Mode == "dualsense")
            {
                DriverStatus drivers = studio.Drivers.GetStatus();
                if (!drivers.HidHideInstalled || !drivers.UsbReady)
                    return Results.BadRequest(new { error = "DualSense 兼容需要先安装 HidHide 和 USB/IP。" });
            }
            await studio.StartSessionAsync(request.Pid, request.Mode, request.DeviceId);
            return Results.Ok(studio.Session.GetStatus());
        });
        app.MapPost("/api/session/stop", async (StudioService studio) =>
        {
            await studio.StopSessionAsync();
            return Results.Ok(studio.Session.GetStatus());
        });
        app.MapPut("/api/session/playback-gain", (StudioService studio, PlaybackGainRequest request) =>
        {
            studio.Session.SetPlaybackGain(request.Gain);
            return Results.Ok(studio.Session.GetStatus());
        });

        app.MapGet("/api/drivers", (StudioService studio) => Results.Ok(studio.Drivers.GetStatus()));
        app.MapPost("/api/drivers/manage", async (StudioService studio, DriverActionRequest request) =>
            Results.Ok(new { message = await studio.Drivers.ManageAsync(request.Driver, request.Action, request.Confirm) }));

        app.MapGet("/api/options", (StudioService studio) => Results.Ok(studio.GetOptions()));
        app.MapPut("/api/options", (StudioService studio, AppOptions options) =>
        {
            studio.SaveOptions(options);
            return Results.Ok(studio.GetOptions());
        });
    }

    private static bool AllowedHost(HttpContext context, int port)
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

    private static bool AllowedMutation(HttpContext context)
    {
        if (HttpMethods.IsGet(context.Request.Method) || HttpMethods.IsHead(context.Request.Method)
            || HttpMethods.IsOptions(context.Request.Method))
        {
            return true;
        }
        if (context.Request.Headers["X-BT-Haptics-Request"] != "1") return false;
        return context.Request.ContentType?.StartsWith("application/json", StringComparison.OrdinalIgnoreCase) == true;
    }

    private static async Task ServeIndex(HttpContext context) =>
        await WriteResource(context, "index.html", "text/html; charset=utf-8");

    private static async Task ServeStyles(HttpContext context) =>
        await WriteResource(context, "styles.css", "text/css; charset=utf-8");

    private static async Task ServeScript(HttpContext context) =>
        await WriteResource(context, "app.js", "text/javascript; charset=utf-8");

    private static async Task ServeFavicon(HttpContext context) =>
        await WriteResource(context, "favicon.svg", "image/svg+xml");

    private static async Task WriteResource(HttpContext context, string name, string contentType)
    {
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

public sealed record PlaybackGainRequest(int Gain);
public sealed record DriverActionRequest(string Driver, string Action, bool Confirm);
