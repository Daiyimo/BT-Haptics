// SPDX-License-Identifier: GPL-3.0-only
namespace KP70Studio.Core;

// Order is part of the audio worker ABI. Targets are shoulder, grip, recoil and damping.
public sealed record EffectNode(bool Enabled, int Target, int Priority, int Gain = 100,
    int Sensitivity = 100, int Threshold = 0, int Attack = 0, int Hold = 0, int Release = 0, int Cooldown = 0)
{
    internal EffectNode Normalize(int slot) => this with
    {
        Target = slot == 5 ? 3 : Math.Clamp(Target, 0, 2),
        Priority = Math.Clamp(Priority, 0, 100), Gain = Math.Clamp(Gain, 0, 100),
        Sensitivity = Math.Clamp(Sensitivity, 10, 250), Threshold = Math.Clamp(Threshold, 0, 100),
        Attack = Math.Clamp(Attack, 0, 100), Hold = Math.Clamp(Hold, 0, 200),
        Release = Math.Clamp(Release, 0, 500), Cooldown = Math.Clamp(Cooldown, 0, 500)
    };
}

public sealed record DynamicMix(int Duck = 45, int Recovery = 240, int Knee = 80, int Fatigue = 25)
{
    internal DynamicMix Normalized() => new(Math.Clamp(Duck, 0, 100), Math.Clamp(Recovery, 30, 1500),
        Math.Clamp(Knee, 40, 100), Math.Clamp(Fatigue, 0, 85));
}

public sealed record EffectRack(bool Enabled = false, EffectNode[]? Nodes = null, DynamicMix? Mixer = null)
{
    private static readonly EffectNode[] Defaults =
    [
        new(true, 0, 90), new(false, 1, 80), new(true, 1, 50), new(true, 2, 100),
        new(false, 2, 75), new(true, 3, 60), new(false, 0, 55), new(false, 0, 85),
        new(false, 1, 40), new(false, 1, 20)
    ];

    internal EffectRack Normalized() => this with
    {
        Mixer = Mixer?.Normalized(),
        Nodes = Defaults.Select((fallback, i) => Nodes?.ElementAtOrDefault(i)?.Normalize(i) ?? fallback).ToArray()
    };

    // Adaptive audio does not consume frequency control points. A negative point
    // count makes this optional payload invisible to legacy decoders.
    internal void Encode(Span<int> words)
    {
        const int start = SettingsLayout.CURVE_BASE / sizeof(int);
        words[start] = -70701;
        words[start+1] = Mixer is { } m ? 1 | m.Duck << 8 | m.Knee << 16 | m.Fatigue << 24 : 0;
        words[start+2] = Mixer?.Recovery ?? 0;
        words[start+3] = 0;
        for (int i = 0; i < Defaults.Length; i++)
        {
            int offset = start + 4 + i * 4;
            var n = Nodes![i];
            words[offset] = (n.Enabled ? 1 : 0) | n.Target << 8 | n.Gain << 16 | n.Sensitivity << 24;
            words[offset+1] = n.Threshold | n.Priority << 8 | n.Attack << 16;
            words[offset+2] = n.Hold | n.Release << 16;
            words[offset+3] = n.Cooldown;
        }
    }
}
