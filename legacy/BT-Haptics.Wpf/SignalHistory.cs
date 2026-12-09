using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Windows;
using System.Windows.Media;

namespace KP70Studio;

public sealed class SignalHistory : FrameworkElement
{
	private static readonly long WindowTicks = 8 * Stopwatch.Frequency;
	private readonly Queue<(long Time, double Level)> samples = new();

	internal void Record(double level)
	{
		long time = Stopwatch.GetTimestamp();
		while (samples.TryPeek(out var sample) && (sample.Time < time - WindowTicks || samples.Count >= 256))
		{
			samples.Dequeue();
		}
		samples.Enqueue((time, Math.Clamp(level, 0, 100)));
		InvalidateVisual();
	}

	internal void Clear()
	{
		samples.Clear();
		InvalidateVisual();
	}

	internal void SetPreviewData(ReadOnlySpan<double> levels)
	{
		samples.Clear();
		long now = Stopwatch.GetTimestamp();
		for (int index = 0; index < levels.Length; index++)
		{
			long time = now - WindowTicks + WindowTicks * index / Math.Max(1, levels.Length - 1);
			samples.Enqueue((time, Math.Clamp(levels[index], 0, 100)));
		}
		InvalidateVisual();
	}

	protected override void OnRender(DrawingContext context)
	{
		base.OnRender(context);
		if (ActualWidth < 8 || ActualHeight < 8)
		{
			return;
		}

		var plot = new Rect(2, 2, ActualWidth - 4, ActualHeight - 4);
		var grid = new Pen(Palette.Brush("Border"), 1);
		for (int row = 0; row <= 4; row++)
		{
			double y = plot.Top + plot.Height * row / 4;
			context.DrawLine(grid, new Point(plot.Left, y), new Point(plot.Right, y));
		}
		for (int column = 0; column <= 8; column++)
		{
			double x = plot.Left + plot.Width * column / 8;
			context.DrawLine(grid, new Point(x, plot.Top), new Point(x, plot.Bottom));
		}

		if (samples.Count < 2)
		{
			return;
		}
		long latest = 0;
		foreach (var sample in samples)
		{
			latest = sample.Time;
		}
		var line = new StreamGeometry();
		var area = new StreamGeometry();
		Point end = default;
		using (StreamGeometryContext trace = line.Open())
		using (StreamGeometryContext shade = area.Open())
		{
			bool first = true;
			foreach (var sample in samples)
			{
				double x = plot.Right - (latest - sample.Time) / (double)WindowTicks * plot.Width;
				end = new Point(x, plot.Bottom - sample.Level / 100 * plot.Height);
				if (first)
				{
					trace.BeginFigure(end, false, false);
					shade.BeginFigure(new Point(x, plot.Bottom), true, true);
					first = false;
				}
				else
				{
					trace.LineTo(end, true, true);
				}
				shade.LineTo(end, false, false);
			}
			shade.LineTo(new Point(end.X, plot.Bottom), false, false);
		}
		var fill = Palette.Brush("Signal").Clone();
		fill.Opacity = 0.19;
		var pen = new Pen(Palette.Brush("Signal"), 2) { LineJoin = PenLineJoin.Round };
		context.DrawGeometry(fill, null, area);
		context.DrawGeometry(null, pen, line);
		context.DrawEllipse(Palette.Brush("Signal"), null, end, 2.5, 2.5);
	}
}
