// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using KP70Studio.Core;
using Microsoft.AspNetCore.Builder;
using Microsoft.AspNetCore.Http;

namespace KP70Studio.Web;

internal static class BridgeLab
{
    internal static void Map(WebApplication app, string trustedExecutable)
    {
        const string route = "/api/session/bridge-loopback";
        string page = Page.Replace("{{route}}", route)
            .Replace("{{mode}}", "软件回环")
            .Replace("{{description}}", "只验证软件启停与清理。不附加虚拟手柄，不操作实体手柄或驱动。");
        app.MapGet("/bridge-lab/", (HttpContext context) =>
        {
            string nonce = Convert.ToBase64String(System.Security.Cryptography.RandomNumberGenerator.GetBytes(18));
            context.Response.Headers["Content-Security-Policy"] = WebApi.ContentPolicy(nonce);
            context.Response.Headers.CacheControl = "no-store";
            return Results.Content(page.Replace("{{nonce}}", nonce), "text/html; charset=utf-8");
        });
        app.MapPost(route, async (StudioService studio) =>
        {
            await studio.StartBridgeLabAsync(trustedExecutable);
            return Results.Ok(studio.Session.GetStatus());
        });
    }

    private const string Page = """
        <!doctype html><html lang="zh-CN"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
        <title>BT-Haptics 桥接实验</title><style nonce="{{nonce}}">
        body{font:16px system-ui,sans-serif;max-width:48rem;margin:3rem auto;padding:0 1rem;color:#1d2734}
        button{font:inherit;padding:.55rem .8rem;margin:.2rem .4rem .2rem 0}pre{white-space:pre-wrap}
        </style>
        <h1>DualSense 桥接实验</h1>
        <p>{{description}}</p>
        <button id="start" disabled>启动{{mode}}</button><button id="stop" disabled>停止{{mode}}</button>
        <pre id="state" role="status" aria-live="polite">正在读取会话…</pre>
        <p><a href="/release/">返回 BT-Haptics</a></p>
        <script nonce="{{nonce}}">
        const start = document.getElementById("start"), stop = document.getElementById("stop");
        const status = document.getElementById("state");
        let current, busy = false, revision = 0, lastError = "";
        const isLab = s => s?.engine === "DualSense 桥接实验 · {{mode}}";
        const canStart = s => !!s && ["stopped", "error"].includes(s.state);
        const canStop = s => isLab(s) && ["starting", "running"].includes(s.state) && !!s.sessionId;
        function show() {
          start.disabled = busy || !canStart(current);
          stop.disabled = busy || !canStop(current);
          const labels = {starting:"正在启动", running:"运行中", stopping:"正在退出", stopped:"已停止", error:"错误"};
          status.textContent = [lastError, current && labels[current.state], current?.message].filter(Boolean).join("\n") || "正在读取会话…";
        }
        async function poll() {
          if (busy) return;
          const seen = revision;
          try {
            const response = await fetch("/api/session", {cache:"no-store"});
            if (!response.ok) throw Error("无法读取本地会话");
            const value = await response.json();
            if (seen === revision && !busy) { current = value; show(); }
          } catch(e) {
            if (seen === revision && !busy) { current = null; lastError = e.message; show(); }
          }
        }
        async function command(path, body) {
          if (busy) return;
          ++revision;
          busy = true; lastError = ""; show();
          try {
            const response = await fetch(path, {method:"POST", headers:{"Content-Type":"application/json","X-BT-Haptics-Request":"1"}, body:JSON.stringify(body)});
            const value = await response.json();
            if (!response.ok) throw Error(value.error || "请求未完成");
            current = value;
          } catch(e) { lastError = e.message; }
          finally { busy = false; show(); }
        }
        start.onclick = () => { if(canStart(current)) void command("{{route}}", {}); };
        stop.onclick = () => { if(canStop(current)) void command("/api/session/stop", {sessionId:current.sessionId}); };
        void poll(); setInterval(poll, 500);
        </script></html>
        """;
}
