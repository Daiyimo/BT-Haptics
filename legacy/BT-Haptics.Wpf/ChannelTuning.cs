namespace KP70Studio;

internal sealed record ChannelTuning(int Gain, int Sensitivity, int Threshold, int[]? Curve = null, int Base = 9, int Kick = 30, int Start = 12, int Frequency = 20, double[][]? Points = null, int Travel = 9);
