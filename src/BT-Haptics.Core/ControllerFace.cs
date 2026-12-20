// SPDX-License-Identifier: GPL-3.0-only
namespace KP70Studio.Core;

// Front view in 460 × 342 units. Both the offline renderer and the WebUI use
// these centers. The original 706D has its own 738 × 552 overlay.
public sealed record ControllerFace(string Key, int Lx, int Ly, int Rx, int Ry, int Dx, int Dy,
    int Fx, int Fy, int Step, int ViewX, int MenuX, int NavY, int HomeX, int HomeY)
{
    private static readonly Dictionary<string, ControllerFace> Faces = new ControllerFace[]
    {
        new("kp20", 131,125, 280,182, 179,183, 329,125,26, 184,276,103,246,129),
        new("kp20jcb", 124,120, 284,183, 177,183, 336,121,28, 182,278,98,249,126),
        new("kp20zhs", 129,118, 282,181, 179,179, 331,120,26, 185,276,98,246,125),
        new("kp20eb", 130,124, 280,183, 183,185, 329,124,27, 200,260,120,230,136),
        new("kp40plain", 121,115, 285,180, 175,179, 338,115,28, 180,280,92,248,121),
        new("kp40jgl", 128,124, 282,185, 178,184, 330,124,27, 183,276,103,247,129),
        new("kp40mm", 127,121, 281,183, 178,181, 331,122,27, 183,276,100,246,126),
        new("kp40ymh", 125,113, 286,170, 179,177, 338,112,28, 182,278,90,230,115),
        new("kp40fcb", 130,123, 282,183, 179,183, 332,123,27, 184,277,101,247,128),
        new("kp40dch", 121,124, 284,187, 176,186, 335,125,28, 181,278,102,248,130),
        new("kp40mbkt", 128,111, 281,169, 181,176, 332,111,27, 183,276,91,230,115),
        new("kp40mhfl", 128,111, 281,169, 181,176, 332,111,27, 183,276,91,230,115),
        new("kp40e", 128,125, 280,181, 181,188, 333,121,27, 183,276,102,230,126),
        new("kp50B", 110,124, 283,187, 176,186, 351,132,26, 174,285,236,248,236),
        new("kp50C", 110,124, 283,187, 176,186, 351,132,26, 174,285,236,248,236),
        new("kp50jxjb", 113,106, 281,162, 177,161, 347,113,25, 175,284,214,248,214),
        new("kp50jxjf", 113,113, 281,171, 177,171, 347,119,25, 175,284,222,248,222),
        new("pangu", 115,121, 280,182, 178,182, 341,122,24, 183,277,86,230,121)
    }.ToDictionary(face => face.Key);

    public static bool HasPhoto(string key) => DeviceCatalog.Models.Any(m => m.Art == key && m.Code != "KP70C");

    public static ControllerFace? ForPid(string pid)
    {
        var model = DeviceCatalog.Find(pid);
        if (model.Art is not { } key || model.Code == "KP70C") return null;
        if (key.StartsWith("kp70", StringComparison.Ordinal))
            return new(key, 130,114, 278,175, 181,172, 330,112,26, 183,277,90,230,116);
        return Faces.GetValueOrDefault(key);
    }
}
