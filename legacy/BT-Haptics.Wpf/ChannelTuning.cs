using System;
using System.Linq;

namespace KP70Studio;

internal sealed record ChannelTuning(int Gain, int Sensitivity, int Threshold, int[]? Curve = null, int Base = 9, int Kick = 30, int Start = 12, int Frequency = 20, double[][]? Points = null, int Travel = 9)
{
    public ChannelTuning Normalized(bool forceTrigger = false) => this with
    {
        Gain = Math.Clamp(Gain, 0, 100),
        Sensitivity = Math.Clamp(Sensitivity, 10, 250),
        Threshold = Math.Clamp(Threshold, 0, 100),
        Base = Math.Clamp(Base, 0, forceTrigger ? 36 : 100),
        Kick = Math.Clamp(Kick, 0, forceTrigger ? 60 : 100),
        Start = Math.Clamp(Start, 0, forceTrigger ? 40 : 100),
        Frequency = Math.Clamp(Frequency, forceTrigger ? 1 : 0, forceTrigger ? 63 : 100),
        Travel = Math.Clamp(Travel, 0, 100),
        Curve = Curve is { Length: 7 } bands ? bands.Select(value => Math.Clamp(value, 0, 100)).ToArray() : null,
        Points = FrequencyCurve.ValidPoints(Points) ? Points : null
    };
}
