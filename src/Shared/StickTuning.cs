// SPDX-License-Identifier: GPL-3.0-only
namespace BTHaptics.BridgeProtocol;

// Fixed, equally spaced x coordinates keep control points ordered by construction.
public sealed record StickTuning(bool Enabled = false, bool Axial = false, int Inner = 0, int Outer = 0,
    int Anti = 0, int Limit = 100, int Quarter = 25, int Middle = 50, int Upper = 75, int Smoothing = 0)
{
    public StickTuning Normalized()
    {
        int limit = Math.Clamp(Limit, 15, 100);
        int middle = Math.Clamp(Middle, 0, 100);
        return this with
        {
            Inner = Math.Clamp(Inner, 0, 40), Outer = Math.Clamp(Outer, 0, 40),
            Limit = limit, Anti = Math.Clamp(Anti, 0, Math.Min(30, limit - 1)),
            Quarter = Math.Clamp(Quarter, 0, middle), Middle = middle,
            Upper = Math.Clamp(Upper, middle, 100), Smoothing = Math.Clamp(Smoothing, 0, 100)
        };
    }

    internal double Response(double raw)
    {
        if (!double.IsFinite(raw)) return 0;
        if (!Enabled) return Math.Clamp(raw, 0, 1);
        if (raw <= Inner / 100d) return 0;
        double t = Math.Min(1, (100 * raw - Inner) / (100 - Inner - Outer));
        // Uniform PCHIP. Slopes are in units of one segment, including one-sided endpoints.
        Span<double> y = stackalloc double[] { 0, Quarter, Middle, Upper, 100 };
        double a = y[1], b = y[2] - y[1], c = y[3] - y[2], d = 100 - y[3];
        static double Slope(double l, double r) => l * r == 0 ? 0 : 2 * l * r / (l + r);
        Span<double> m = stackalloc double[] { Math.Max(0, (3*a-b)/2), Slope(a,b), Slope(b,c),
            Slope(c,d), Math.Max(0, (3*d-c)/2) };
        int i = Math.Min(3, (int)(4*t));
        double u = 4*t-i, v = 1-u;
        double curve = (1+2*u)*v*v*y[i] + u*v*v*m[i] + (1+2*v)*u*u*y[i+1] - u*u*v*m[i+1];
        return (Anti + (Limit - Anti) * Math.Clamp(curve, 0, 100) / 100) / 100;
    }

    internal (double X, double Y) Transform(double x, double y)
    {
        if (!double.IsFinite(x) || !double.IsFinite(y)) return (0, 0);
        if (!Enabled) return (x, y);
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
    private double lastX, lastY;
    private bool initialized;

    public (short X, short Y) Apply(short x, short y, double seconds)
    {
        if (!tuning.Enabled) return (x, y);
        static double Unit(short value) => value / (value < 0 ? 32768d : 32767d);
        static short Axis(double value) => (short)Math.Round(Math.Clamp(value, -1, 1) * (value < 0 ? 32768 : 32767));
        var (tx, ty) = tuning.Transform(Unit(x), Unit(y));
        if (initialized && tuning.Smoothing > 0 && seconds is > 0 and < 0.1)
        {
            double alpha = 1 - Math.Exp(-seconds * 1000 / tuning.Smoothing);
            // Release the neutral zone immediately to avoid phantom steering.
            if (tx != 0) tx = lastX + alpha * (tx - lastX);
            if (ty != 0) ty = lastY + alpha * (ty - lastY);
        }
        initialized = true;
        lastX = tx;
        lastY = ty;
        return (Axis(tx), Axis(ty));
    }
}
