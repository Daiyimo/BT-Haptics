using System.Windows;
using System.Windows.Media;

namespace KP70Studio;

internal static class Palette
{
	private static readonly string[] Keys =
	{
		"Surface", "Panel", "Inset", "Footer", "Hero", "Hover", "Selected", "Border", "Track", "Accent",
		"Muted", "Knob", "Text", "OnAccent", "Signal"
	};

	public static Brush Brush(string key)
	{
		return (Brush)Application.Current.Resources[key];
	}

	public static void Apply(string theme)
	{
		string[] colors = (theme switch
		{
			"dark" => "101218 1A1D27 131620 171A23 221D32 262A39 35243B 34384A 34394C FB719D AEB3C6 FDF4F9 F7F6FC 210C17 A898FF",
			"light" => "F4F3F8 FFFFFF F1EEF7 FFFFFF 2D1731 F8EBF2 F9E1EE DFD9E9 E8E2EE B71355 645B72 FFFFFF 221830 FFFFFF 6843BC",
			_ => "15131D 201C2D 181522 1A1725 211225 2C243B 442743 382E48 3A304C FF6899 B9AFC6 FFF3FA F9F3FB 28091C B69EFF"
		}).Split(' ');
		ResourceDictionary resources = Application.Current.Resources;
		for (int i = 0; i < Keys.Length; i++)
		{
			Color color = (Color)ColorConverter.ConvertFromString("#" + colors[i]);
			resources[Keys[i]] = new SolidColorBrush(color);
		}
		resources["Danger"] = new SolidColorBrush(theme != "light" ? Color.FromRgb(byte.MaxValue, 149, 159) : Color.FromRgb(166, 26, 49));
		resources["DangerFill"] = new SolidColorBrush(Color.FromRgb(166, 26, 49));
	}
}
