// SPDX-License-Identifier: GPL-3.0-only
namespace BTHaptics.BridgeProtocol;

public sealed record TriggerCurve(int Inner = 0, int Limit = 100, string Curve = "linear")
{
    internal TriggerCurve Normalized() => new(Math.Clamp(Inner, 0, 40), Math.Clamp(Limit, 15, 100),
        Curve is "exp" or "quick" ? Curve : "linear");

    internal byte Apply(byte raw)
    {
        double t = Math.Clamp((raw * (100d / 255) - Inner) / (100 - Inner), 0, 1);
        double value = Curve switch { "exp" => t*t, "quick" => t*(2-t), _ => t };
        return (byte)Math.Round(value * Limit * 255 / 100);
    }
}

// Missing Right links both sticks. Only the outer record holds the two trigger curves.
// Optional half-segment ordinates let old three-point profiles retain their exact knots.
public sealed record StickTuning(bool Enabled = false, bool Axial = false, int Inner = 0, int Outer = 0,
    int Anti = 0, int Limit = 100, int Quarter = 25, int Middle = 50, int Upper = 75, int Smoothing = 0,
    int ScaleX = 100, int ScaleY = 100, string Curve = "pchip", bool Dynamic = false,
    int Cutoff = 15, int Beta = 6, int? Point1 = null, int? Point3 = null,
    int? Point5 = null, int? Point7 = null, StickTuning? Right = null,
    TriggerCurve? Lt = null, TriggerCurve? Rt = null)
{
    public StickTuning Normalized()
    {
        int limit = Math.Clamp(Limit, 15, 100);
        int middle = Math.Clamp(Middle, 0, 100);
        int quarter = Math.Clamp(Quarter, 0, middle), upper = Math.Clamp(Upper, middle, 100);
        static int? Knot(int? y, int lo, int hi) => y.HasValue ? Math.Clamp(y.Value, lo, hi) : null;
        return this with
        {
            Inner = Math.Clamp(Inner, 0, 40), Outer = Math.Clamp(Outer, 0, 40),
            Limit = limit, Anti = Math.Clamp(Anti, 0, Math.Min(30, limit - 1)),
            Quarter = quarter, Middle = middle, Upper = upper, Smoothing = Math.Clamp(Smoothing, 0, 100),
            Point1 = Knot(Point1, 0, quarter), Point3 = Knot(Point3, quarter, middle),
            Point5 = Knot(Point5, middle, upper), Point7 = Knot(Point7, upper, 100),
            ScaleX = Math.Clamp(ScaleX, 25, 200), ScaleY = Math.Clamp(ScaleY, 25, 200),
            Curve = Curve is "linear" or "exp" or "s" ? Curve : "pchip",
            Cutoff = Math.Clamp(Cutoff, 5, 100), Beta = Math.Clamp(Beta, 0, 30),
            Right = Right is null ? null : (Right with { Enabled = Enabled, Right = null, Lt = null, Rt = null }).Normalized(),
            Lt = Lt?.Normalized(), Rt = Rt?.Normalized()
        };
    }

    internal double Response(double raw)
    {
        if (!double.IsFinite(raw)) return 0;
        if (!Enabled) return Math.Clamp(raw, 0, 1);
        if (raw <= Inner / 100d) return 0;
        double t = Math.Min(1, (100 * raw - Inner) / (100 - Inner - Outer));
        double curve = Curve switch
        {
            "linear" => t, "exp" => t*t, "s" => t*t*(3-2*t), _ => Pchip(t)
        };
        return (Anti + (Limit - Anti) * Math.Clamp(curve, 0, 1)) / 100;
    }

    // Coordinates are in eighths. Compute only the two slopes needed by this segment.
    private double Pchip(double t)
    {
        ReadOnlySpan<int> points = stackalloc int[] { 0, Point1 ?? -1, Quarter, Point3 ?? -1,
            Middle, Point5 ?? -1, Upper, Point7 ?? -1, 100 };
        Span<int> x = stackalloc int[9];
        int n = 0;
        for (int k = 0; k < points.Length; k++) if (points[k] >= 0) x[n++] = k;
        x = x[..n];
        double pos = t*8;
        int i = 0;
        while (i < n-2 && pos > x[i+1]) i++;
        double h = x[i+1]-x[i], u = (pos-x[i])/h, v = 1-u;
        return ((1+2*u)*v*v*points[x[i]] + u*v*v*h*Slope(i, x, points)
            + (1+2*v)*u*u*points[x[i+1]] - u*u*v*h*Slope(i+1, x, points)) / 100;

        static double Slope(int k, ReadOnlySpan<int> x, ReadOnlySpan<int> y)
        {
            bool edge = k == 0 || k == x.Length-1;
            int step = k == x.Length-1 ? -1 : 1;
            int a = edge ? x[k] : x[k-1], b = edge ? x[k+step] : x[k], c = x[k+(edge ? 2 : 1)*step];
            double l = b-a, r = c-b;
            double d = (y[b]-y[a])/l, f = (y[c]-y[b])/r;
            if (edge) return Math.Max(0, ((2*l+r)*d-l*f)/(l+r));
            return d*f == 0 ? 0 : 3*(l+r)/((l+2*r)/d+(2*l+r)/f);
        }
    }

    internal (double X, double Y) Transform(double x, double y)
    {
        if (!double.IsFinite(x) || !double.IsFinite(y)) return (0, 0);
        if (!Enabled) return (x, y);
        x *= ScaleX / 100d;
        y *= ScaleY / 100d;
        if (Axial) return (Math.CopySign(Response(Math.Abs(x)), x), Math.CopySign(Response(Math.Abs(y)), y));
        double length = Math.Sqrt(x*x + y*y);
        if (length == 0) return (0, 0);
        double gain = Response(length) / length;
        return (x * gain, y * gain);
    }
}

// One filter instance per physical stick, scoped to one bridge session.
internal sealed class StickFilter(StickTuning tuning)
{
    private readonly AxisFilter xFilter = new(), yFilter = new();

    public (byte Lt, byte Rt) Triggers(byte lt, byte rt) => !tuning.Enabled ? (lt, rt) :
        (tuning.Lt?.Apply(lt) ?? lt, tuning.Rt?.Apply(rt) ?? rt);

    public (short X, short Y) Apply(short x, short y, double seconds)
    {
        if (!tuning.Enabled) return (x, y);
        static double Unit(short value) => value / (value < 0 ? 32768d : 32767d);
        static short Axis(double value) => (short)Math.Round(Math.Clamp(value, -1, 1) * (value < 0 ? 32768 : 32767));
        var (tx, ty) = tuning.Transform(Unit(x), Unit(y));
        return (Axis(xFilter.Step(tx, seconds, tuning)), Axis(yFilter.Step(ty, seconds, tuning)));
    }

    private sealed class AxisFilter
    {
        private double raw, speed, last;
        private bool initialized;

        public double Step(double value, double dt, StickTuning cfg)
        {
            double alpha = 1;
            if (!initialized || value == 0 || !(dt is > 0 and < 0.1)) speed = 0;
            else if (cfg.Dynamic)
            {
                static double Weight(double hz, double dt) => 1 / (1 + 1 / (2*Math.PI*hz*dt));
                speed += Weight(1, dt) * ((value-raw)/dt - speed);
                alpha = Weight(cfg.Cutoff / 10d + cfg.Beta * Math.Abs(speed), dt);
            }
            else if (cfg.Smoothing > 0) alpha = 1 - Math.Exp(-dt * 1000 / cfg.Smoothing);
            initialized = true;
            raw = value;
            last = alpha == 1 ? value : last + alpha * (value-last);
            return last;
        }
    }
}
