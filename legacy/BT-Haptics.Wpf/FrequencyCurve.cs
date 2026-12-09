using System;
using System.Collections.Generic;
using System.Globalization;
using System.Diagnostics.CodeAnalysis;
using System.Linq;
using System.Windows;
using System.Windows.Input;
using System.Windows.Media;

namespace KP70Studio;

public sealed class FrequencyCurve : FrameworkElement
{
	internal const int BandCount = 7;

	internal const int MaxPoints = 24;

	private static readonly string[] Labels = new string[7] { "40 Hz", "100", "250", "630", "1.6 k", "4 k", "10 k" };

	private readonly List<Point> points = new List<Point>();

	private int drag = -1;

	private bool active;

	private static Brush Background => Palette.Brush("Inset");

	private static Brush Label => Palette.Brush("Muted");

	private static Brush Accent => Palette.Brush("Accent");

	private static Brush Inactive => Palette.Brush("Muted");

	private static Pen GridLine => new Pen(Palette.Brush("Border"), 1.0);

	private Rect Plot => new Rect(39.0, 14.0, Math.Max(1.0, base.ActualWidth - 64.0), Math.Max(1.0, base.ActualHeight - 43.0));

	internal event Action<int[]>? Edited;

	public FrequencyCurve()
	{
		base.Focusable = true;
		base.Cursor = Cursors.Cross;
	}

	internal double[][] GetPoints()
	{
		return points.Select((Point point) => new double[2] { point.X, point.Y }).ToArray();
	}

	internal static bool ValidPoints([NotNullWhen(true)] double[][]? points)
	{
		if (points != null)
		{
			int num = points.Length;
			if (num >= 3 && num <= 24 && points.All((double[] point) => point != null && point.Length == 2 && point.All((double value) => value >= 0.0 && value <= 1.0)))
			{
				return points.Zip(points.Skip(1)).All(((double[] First, double[] Second) pair) => pair.Second[0] - pair.First[0] >= 0.009999);
			}
		}
		return false;
	}

	internal void SetValues(int[] curve, bool enabled, double[][]? savedPoints = null)
	{
		points.Clear();
		if (enabled && ValidPoints(savedPoints))
		{
			points.AddRange(savedPoints.Select((double[] point) => new Point(point[0], point[1])));
		}
		else
		{
			for (int num = 0; num < 7; num++)
			{
				points.Add(new Point((double)num / 6.0, (double)Math.Clamp(curve[num], 0, 100) / 100.0));
			}
		}
		active = enabled;
		InvalidateVisual();
	}

	private int[] Resample()
	{
		int[] array = new int[7];
		for (int i = 0; i < 7; i++)
		{
			double x = (double)i / 6.0;
			array[i] = (int)Math.Round(ValueAt(x) * 100.0);
		}
		return array;
	}

	private double ValueAt(double x)
	{
		if (points.Count == 0)
		{
			return 0.0;
		}
		if (x <= points[0].X)
		{
			return points[0].Y;
		}
		for (int i = 1; i < points.Count; i++)
		{
			if (!(x > points[i].X))
			{
				Point point = points[i - 1];
				Point point2 = points[i];
				double num = Math.Max(1E-06, point2.X - point.X);
				return point.Y + (point2.Y - point.Y) * (x - point.X) / num;
			}
		}
		List<Point> list = points;
		return list[list.Count - 1].Y;
	}

	private Point ToScreen(Rect plot, Point p)
	{
		return new Point(plot.Left + plot.Width * p.X, plot.Bottom - plot.Height * p.Y);
	}

	private Point ToUnit(Rect plot, Point p)
	{
		return new Point(Math.Clamp((p.X - plot.Left) / plot.Width, 0.0, 1.0), Math.Clamp((plot.Bottom - p.Y) / plot.Height, 0.0, 1.0));
	}

	protected override void OnRender(DrawingContext drawing)
	{
		Rect plot = Plot;
		drawing.DrawRoundedRectangle(Background, null, new Rect(base.RenderSize), 9.0, 9.0);
		for (int i = 0; i <= 2; i++)
		{
			double num = plot.Top + plot.Height * (double)i / 2.0;
			drawing.DrawLine(GridLine, new Point(plot.Left, num), new Point(plot.Right, num));
			Text(drawing, (100 - i * 50).ToString(CultureInfo.InvariantCulture), 5.0, num - 7.0, centred: false);
		}
		Pen pen = new Pen(active ? Accent : Inactive, 2.0);
		for (int j = 0; j < 7; j++)
		{
			double x = plot.Left + plot.Width * (double)j / 6.0;
			drawing.DrawLine(GridLine, new Point(x, plot.Top), new Point(x, plot.Bottom));
			Text(drawing, Labels[j], x, plot.Bottom + 7.0, centred: true);
		}
		for (int k = 1; k < points.Count; k++)
		{
			drawing.DrawLine(pen, ToScreen(plot, points[k - 1]), ToScreen(plot, points[k]));
		}
		foreach (Point point in points)
		{
			Point center = ToScreen(plot, point);
			drawing.DrawEllipse(Background, pen, center, 4.5, 4.5);
		}
	}

	private void Text(DrawingContext drawing, string text, double x, double y, bool centred)
	{
		FormattedText formattedText = new FormattedText(text, CultureInfo.CurrentUICulture, FlowDirection.LeftToRight, new Typeface("Segoe UI"), 11.0, Label, VisualTreeHelper.GetDpi(this).PixelsPerDip);
		drawing.DrawText(formattedText, new Point(centred ? (x - formattedText.Width / 2.0) : x, y));
	}

	private void Changed()
	{
		active = true;
		InvalidateVisual();
		this.Edited?.Invoke(Resample());
	}

	private int HitTest(Point unit)
	{
		for (int i = 0; i < points.Count; i++)
		{
			if ((points[i] - unit).Length < 0.035)
			{
				return i;
			}
		}
		return -1;
	}

	protected override void OnMouseLeftButtonDown(MouseButtonEventArgs e)
	{
		Focus();
		Rect plot = Plot;
		Point unit = ToUnit(plot, e.GetPosition(this));
		if (e.ClickCount == 2)
		{
			if (points.Count < 24 && points.All((Point point) => Math.Abs(point.X - unit.X) >= 0.01))
			{
				points.Add(unit);
				points.Sort((Point a, Point b) => a.X.CompareTo(b.X));
				drag = points.FindIndex((Point p) => Math.Abs(p.X - unit.X) < 1E-06 && Math.Abs(p.Y - unit.Y) < 1E-06);
				Changed();
			}
			e.Handled = true;
		}
		else
		{
			drag = HitTest(unit);
			if (drag >= 0)
			{
				CaptureMouse();
				e.Handled = true;
			}
		}
	}

	protected override void OnMouseMove(MouseEventArgs e)
	{
		if (drag >= 0 && base.IsMouseCaptured)
		{
			Rect plot = Plot;
			Point point = ToUnit(plot, e.GetPosition(this));
			double num = ((drag > 0) ? (points[drag - 1].X + 0.01) : 0.0);
			double num2 = ((drag < points.Count - 1) ? (points[drag + 1].X - 0.01) : 1.0);
			points[drag] = new Point((num <= num2) ? Math.Clamp(point.X, num, num2) : points[drag].X, point.Y);
			Changed();
		}
	}

	protected override void OnMouseLeftButtonUp(MouseButtonEventArgs e)
	{
		if (base.IsMouseCaptured)
		{
			ReleaseMouseCapture();
		}
		drag = -1;
		e.Handled = true;
	}

	protected override void OnMouseRightButtonDown(MouseButtonEventArgs e)
	{
		Point unit = ToUnit(Plot, e.GetPosition(this));
		int num = HitTest(unit);
		if (num > 0 && num < points.Count - 1 && points.Count > 3)
		{
			points.RemoveAt(num);
			Changed();
		}
		e.Handled = true;
	}
}
