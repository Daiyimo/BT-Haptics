// SPDX-License-Identifier: GPL-3.0-only
using KP70Studio.Core;

namespace KP70Studio.Web;

// Original diagrams share the button coordinates of the interactive test overlay.
// Only catalog codes and fixed colors enter SVG markup.
internal static class ControllerArt
{
    internal static IResult Render(string pid)
    {
        var model = new DeviceInfo(pid.ToUpperInvariant(), "", "ready", false, "", false);
        if (!model.NativeRhythm || model.ModelCode is not string code) return Results.NotFound();
        string color = code switch
        {
            "KP70C1" => "#33b99b", "KP70C2" => "#bd5069", "KP70C3" => "#8971ea", "KP70C4" => "#efa14e",
            "KP40E" => "#b99050", "KP50C" => "#9177ea", "KP70A1" => "#d94040",
            _ => code[..4] switch { "KP20" => "#2fa694", "KP40" => "#3880cd", "KP50" => "#6587cb", _ => "#c75257" }
        };
        string shell = pid is "5169" or "516A" || code == "KP70C2" ? "#434756" : "#eff1f6";
        string screen = code.StartsWith("KP50", StringComparison.Ordinal)
            ? """<rect x="310" y="62" width="118" height="78" rx="12" fill="#191d2c"/>""" : "";
        return Results.Text($"""
            <svg xmlns="http://www.w3.org/2000/svg" width="738" height="552" viewBox="0 0 738 552">
              <defs>
                <linearGradient id="shell" x2="0" y2="1"><stop stop-color="{shell}"/><stop offset="1" stop-color="#9fa7bb"/></linearGradient>
                <radialGradient id="key"><stop stop-color="#515566"/><stop offset=".8" stop-color="#222633"/><stop offset="1" stop-color="#12141e"/></radialGradient>
                <g id="stick"><circle r="66" fill="#303444" stroke="{color}" stroke-width="7"/><circle r="52" fill="url(#key)" stroke="#111524" stroke-width="6"/><circle r="39" fill="none" stroke="#5c6070" stroke-width="3"/></g>
              </defs>
              <path fill="#272b39" d="M80 112Q83 4 217 19L272 55H466L521 19Q655 4 658 112Z"/>
              <path fill="url(#shell)" stroke="#767e91" stroke-width="4" d="M182 42Q82 33 51 169Q-37 494 72 515Q130 534 202 373Q215 347 258 349H480Q523 347 536 373Q608 534 666 515Q775 494 687 169Q656 33 556 42Q369 76 182 42Z"/>
              <path d="M58 243L145 329L74 485M680 243L593 329L664 485" stroke="{color}" stroke-width="12" fill="none"/>
              <use href="#stick" x="183" y="158"/><use href="#stick" x="458" y="276"/>
              <path fill="url(#key)" stroke="#24273a" stroke-width="3" d="M259 215H303V255H344V300H303V341H259V300H218V255H259Z"/>
              <g fill="url(#key)"><circle cx="550" cy="214" r="25"/><circle cx="600" cy="166" r="25"/><circle cx="503" cy="167" r="25"/><circle cx="552" cy="117" r="25"/>
              <rect x="264" y="106" width="47" height="31" rx="15"/><rect x="433" y="106" width="47" height="31" rx="15"/><circle cx="369" cy="170" r="22"/></g>
              {screen}
              <g fill="white" font-family="Segoe UI,sans-serif" text-anchor="middle" font-weight="700" font-size="22">
              <text x="550" y="222">A</text><text x="600" y="174">B</text><text x="503" y="175">X</text><text x="552" y="125">Y</text>
              <rect fill="{color}" x="316" y="77" width="106" height="45" rx="12"/><text x="369" y="107">{code}</text></g>
            </svg>
            """, "image/svg+xml");
    }
}
