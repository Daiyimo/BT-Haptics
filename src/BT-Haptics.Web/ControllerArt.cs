// SPDX-License-Identifier: GPL-3.0-only
using KP70Studio.Core;

namespace KP70Studio.Web;

internal static class ControllerArt
{
    internal static IResult Render(string pid, bool photo = true)
    {
        var face = ControllerFace.ForPid(pid);
        if (face is null) return Results.NotFound();
        if (photo && InstalledControllerPhotos.Find(face) is { } png)
            return Results.Bytes(png, "image/png");
        return Results.Text(Draw(face), "image/svg+xml");
    }

    // Original front views for machines without the matching vendor artwork.
    internal static string Draw(ControllerFace f)
    {
        var (light, shell, shade, trim) = f.Key switch
        {
            "kp20eb" or "kp40dch" => ("#53545a","#24252b","#0b0d11","#c8ced5"),
            "kp20zhs" => ("#f0efed","#656565","#212025","#e5273b"),
            "kp40mm" => ("#9995a1","#48464f","#13161b","#e5273b"),
            "kp40jgl" => ("#fff","#cedfeb","#7897bb","#4dcaff"),
            "kp40fcb" => ("#fff","#f3eeea","#cdbfb7","#bc9754"),
            "kp40mbkt" => ("#cceaff","#457bd9","#173f8c","#9ae4ff"),
            "kp40mhfl" => ("#ffd5be","#d34c4d","#792237","#ffcd80"),
            "kp50C" => ("#edf8ff","#c6d7f1","#b285d1","#9d64de"),
            "kp50jxjb" => ("#fff","#dddde6","#898992","#fd751c"),
            "kp50jxjf" => ("#fff0f2","#f1a9b0","#c45866","#b91e65"),
            "kp70a1" => ("#ff7467","#ce2f30","#570d18","#ffda86"),
            "kp70cbh" => ("#75ffed","#00cdd4","#ffe046","#ffe571"),
            "kp70cah" => ("#f64749","#ae252c","#14151b","#efbd80"),
            "kp70cnh" => ("#ffb2ce","#fb507e","#16cadd","#ffc783"),
            "kp70cxh" => ("#fff","#f8b7ce","#c16d8b","#ffebdb"),
            _ => ("#fff","#efeff1","#b3b4bb", f.Key == "kp40e" ? "#c9a467" : "#f21d34")
        };
        bool screen = f.Key.StartsWith("kp50", StringComparison.Ordinal);
        bool vent = f.Key.StartsWith("kp70", StringComparison.Ordinal);
        bool dark = f.Key is "kp20eb" or "kp20zhs" or "kp40mm" or "kp40dch" or "kp70a1" or "kp70cah";
        bool elite = f.Key is "kp40e" or "kp20eb";
        bool graphic = f.Key is "kp40mbkt" or "kp40mhfl" or "kp20zhs" or "kp40mm" or "kp70a1" || f.Key.StartsWith("kp70c", StringComparison.Ordinal);
        string ink = dark ? "#fcfcff" : "#74757d";
        string cap = dark ? "#303036" : "#f3f3f5";
        string body = screen
            ? "M230 41H157L141 30Q100 28 76 80Q42 161 37 233Q35 289 72 305Q84 310 96 295L142 257Q151 250 174 250H286Q309 250 318 257L364 295Q376 310 388 305Q425 289 423 233Q418 161 384 80Q360 28 319 30L303 41Z"
            : vent
            ? "M230 44H159Q83 46 75 93Q43 174 39 242Q37 292 72 305Q80 309 86 302L146 235Q153 227 165 227H295Q307 227 314 235L374 302Q380 309 388 305Q423 292 421 242Q417 174 385 93Q377 46 301 44Z"
            : "M230 52H169Q98 50 80 82C54 130 22 231 35 279Q42 302 62 308Q74 312 90 293L136 245Q144 236 163 236H297Q316 236 324 245L370 293Q386 312 398 308Q418 302 425 279C438 231 406 130 380 82Q362 50 291 52Z";
        string handle = screen
            ? $"""
              <path d="M49 181L99 230 79 282 51 270Z" fill="#2d2e39"/><path d="M49 181L101 223 98 232 46 200Z" fill="{trim}"/>
              <path d="M53 238L80 259 60 254Z" fill="#090916"/><circle cx="80" cy="270" r="6" fill="url(#steel)"/>
              """
            : vent
            ? """
              <path d="M73 147L139 215 80 294Q49 284 48 246Z" fill="none" stroke="#000" stroke-opacity=".15" stroke-width="4"/>
              <path d="M56 226L111 241 91 260 60 252Z" fill="#22232c"/><path d="M61 240L99 250" stroke="#61626b" stroke-width="6"/>
              <rect x="72" y="272" width="22" height="9" rx="4" fill="#000" opacity=".18" transform="rotate(25 83 276)"/>
              """
            : $"""
              <path d="M41 124L109 211 39 300 10 250Z" fill="{(elite ? "#232327" : "url(#grain)")}"/>
              <path d="M46 130L109 211 41 293" fill="none" stroke="#070820" stroke-opacity=".18" stroke-width="1.6"/>
              <path d="M72 178L98 206" stroke="{trim}" stroke-width="5" stroke-linecap="round"/>
              <path d="M71 176L96 203" stroke="white" stroke-opacity=".72" stroke-width="2" stroke-linecap="round"/>
              """;
        string display = screen
            ? $"""
              <path d="M143 31Q230 40 317 31L298 122Q296 141 279 142H181Q164 141 162 122Z" fill="#111217" stroke="#575866" stroke-width="2"/>
              <path d="M151 36L198 136H168Z" fill="white" opacity=".12"/>
              <path d="M186 93H202L211 74 220 110 231 54 241 98 252 76 260 93H274" fill="none" stroke="{trim}" stroke-width="2"/>
              <text x="230" y="127" font-size="10" fill="white" letter-spacing="3">KUNPENG 50</text>
              <rect x="195" y="{f.NavY-6}" width="34" height="12" fill="url(#cap)" stroke="#64666a" rx="4"/>
              """
            : "";
        string motif = graphic
            ? $"""
              <path fill="none" stroke="{trim}" stroke-width="8" d="M32 259L146 87 15 176M304 263L422 129 347 261 432 199"/>
              <path fill="none" stroke="#fff" stroke-width="2" d="M26 243L151 75M32 265L169 74M301 254L433 116M348 274L429 196"/>
              <path d="M40 251L111 195 53 302M395 131L333 233 423 187" fill="#fff" opacity=".38"/>
              """ : "";
        string Key(int x, int y, string label) => $"""
            <g transform="translate({x} {y})">
              <circle cx="1" cy="2" r="13" fill="#101017" opacity=".45"/>
              <circle r="12.4" fill="url(#cap)" stroke="#73747b" stroke-width=".65"/>
              <text y="4" fill="{ink}" font-size="12">{label}</text>
            </g>
            """;
        string Nav(int x,int y,string label) => $"""
            <rect x="{x-12}" y="{y-6}" width="24" height="12" rx="4" stroke="#75757c" stroke-width=".7" fill="url(#cap)"/>
            <text x="{x}" y="{y+3}" fill="{ink}" font-size="9">{label}</text>
            """;
        int logoY = screen ? 155 : f.Key == "kp20eb" ? 91 : f.NavY - 6;
        return $"""
            <svg xmlns="http://www.w3.org/2000/svg" width="920" height="684" viewBox="0 0 460 342" font-family="Segoe UI,sans-serif" text-anchor="middle" font-weight="600">
            <defs>
              <linearGradient id="shell" x2=".25" y2="1"><stop stop-color="{light}"/><stop offset=".44" stop-color="{shell}"/><stop offset="1" stop-color="{shade}"/></linearGradient>
              <linearGradient id="steel"><stop stop-color="#373944"/><stop offset=".18" stop-color="#fcfcff"/><stop offset=".48" stop-color="#83838a"/><stop offset=".7" stop-color="#dedee0"/><stop offset="1" stop-color="#38393f"/></linearGradient>
              <radialGradient id="cap" cx=".4" cy=".25" r=".83"><stop stop-color="{(dark ? "#626268" : "#fff")}"/><stop offset=".77" stop-color="{cap}"/><stop offset="1" stop-color="{(dark ? "#101014" : "#b4b5bb")}"/></radialGradient>
              <radialGradient id="edge" r=".65"><stop offset=".68" stop-color="#10111b" stop-opacity="0"/><stop offset=".93" stop-color="#070811" stop-opacity=".28"/><stop offset="1" stop-color="white" stop-opacity=".7"/></radialGradient>
              <radialGradient id="shadow"><stop offset=".46" stop-color="#000" stop-opacity=".6"/><stop offset="1" stop-color="#000" stop-opacity="0"/></radialGradient>
              <pattern id="grain" width="3" height="3" patternUnits="userSpaceOnUse"><rect width="3" height="3" fill="#000" opacity=".11"/><circle r=".82" cx="1" cy="1" fill="#000" opacity=".21"/><circle r=".65" cx="2" cy="2" fill="#fff" opacity=".65"/></pattern>
              <path id="body" d="{body}"/><clipPath id="bounds"><use href="#body"/></clipPath>
              <g id="grip">
                <path d="M88 76L96 51Q110 34 166 38L181 53Z" fill="url(#steel)" stroke="#575863"/>
                <path d="M97 58Q134 43 168 47" fill="none" stroke="{cap}" stroke-width="5"/>
              </g>
              <g id="side">{handle}</g>
              <g id="stick">
                <ellipse cx="4" cy="7" rx="44" ry="43" fill="url(#shadow)"/>
                <circle r="35" fill="url(#steel)" stroke="#66666d"/>
                <circle r="32" fill="url(#grain)" stroke="{(elite || dark ? trim : cap)}" stroke-width="2.2"/>
                <circle r="28" fill="#16171b"/><circle r="26" fill="url(#steel)"/>
                <circle r="23" fill="{(elite ? "#212126" : cap)}" stroke="#303138"/>
                <circle r="19" stroke="{(elite ? trim : "#87878d")}" fill="url(#shadow)" fill-opacity=".3" stroke-width="1.5"/>
                <circle r="16" stroke="white" stroke-opacity=".4" stroke-width=".7" fill="none"/>
              </g>
            </defs>
            <use href="#grip"/><use href="#grip" transform="translate(460) scale(-1 1)"/>
            <use href="#body" fill="url(#shell)" stroke="{shade}" stroke-width="1.4"/>
            <g clip-path="url(#bounds)">
              <use href="#side"/><use href="#side" transform="translate(460) scale(-1 1)"/>
              <g opacity=".62">{motif}</g>
              <use href="#body" fill="url(#edge)" stroke="#10101a" stroke-opacity=".13" stroke-width="5"/>
              <use href="#body" fill="none" stroke="white" stroke-opacity=".48" stroke-width="2"/>
            </g>
            {display}
            <g transform="translate(230 {logoY}) scale({(screen ? ".55" : "1")})" stroke="{(dark ? "#fff" : trim)}" stroke-width="3.7" stroke-linecap="round">
              <path d="M-17-7H-7M7-7H17M-21 0H21M-19 7H-8M8 7H19"/>
            </g>
            <use href="#stick" x="{f.Lx}" y="{f.Ly}"/><use href="#stick" x="{f.Rx}" y="{f.Ry}"/>
            <g transform="translate({f.Dx} {f.Dy})">
              <circle cx="4" cy="6" r="43" fill="url(#shadow)"/>
              <path d="M-13-32H13L32-13V13L13 32H-13L-32 13V-13Z" fill="url(#cap)" stroke="#65666d"/>
              <path d="M-12-31H12V31H-12Z" fill="#666672" opacity=".12"/>
              <path d="M-31-12H31V12H-31Z" fill="#777780" opacity=".17"/>
              <path d="M-4-20L0-24 4-20M-4 20L0 24 4 20M-20-4L-24 0 -20 4M20-4L24 0 20 4" fill="none" stroke="{ink}" stroke-width="1.6"/>
            </g>
            {Key(f.Fx, f.Fy + f.Step, "A")}{Key(f.Fx + f.Step, f.Fy, "B")}{Key(f.Fx - f.Step, f.Fy, "X")}{Key(f.Fx, f.Fy - f.Step, "Y")}
            {Nav(f.ViewX, f.NavY, "↩")}{Nav(f.MenuX, f.NavY, "≡")}{Nav(f.HomeX, f.HomeY, "⌂")}
            </svg>
            """;
    }
}
