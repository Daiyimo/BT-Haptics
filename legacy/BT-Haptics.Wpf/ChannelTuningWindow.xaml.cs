using System;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;

namespace KP70Studio;

public partial class ChannelTuningWindow : Window
{
	private record Choice(int Index, string Name);

	private static readonly string[] Names = new string[6] { "左肩键", "右肩键", "左握把", "右握把", "左扳机", "右扳机" };

	private readonly ChannelTuning[] common;

	private readonly ChannelTuning?[] overrides;

	private readonly bool linear;

	private readonly bool linearEffects;

	private readonly Action changed;

	private bool loading;

	internal ChannelTuningWindow(int[] available, ChannelTuning[] common, ChannelTuning?[] overrides, bool linear, bool linearEffects, Action changed, bool demoMode)
	{
		this.common = common;
		this.overrides = overrides;
		this.linear = linear;
		this.linearEffects = linearEffects;
		this.changed = changed;
		InitializeComponent();
		if (demoMode)
		{
			Title += " · 离线演示";
			DemoNotice.Visibility = Visibility.Visible;
		}
		Curve.Edited += OnCurveEdited;
		ChannelPicker.ItemsSource = available.Select((int i) => new Choice(i, Names[i])).ToArray();
		ChannelPicker.SelectedIndex = 0;
	}

	private static int[] SuggestedCurve(int index)
	{
		if ((uint)(index - 2) <= 1u)
		{
			return new int[7] { 65, 90, 55, 10, 0, 0, 0 };
		}
		return new int[7] { 0, 0, 0, 15, 70, 90, 65 };
	}

	private void ChannelChanged(object sender, SelectionChangedEventArgs args)
	{
		if (ChannelPicker.SelectedItem is Choice choice)
		{
			LoadChannel(choice.Index);
		}
	}

	private void LoadChannel(int index)
	{
		ChannelTuning channelTuning = overrides[index] ?? common[index];
		loading = true;
		Gain.Maximum = ((index >= 4 && !linear) ? 60 : 100);
		Threshold.Minimum = ((index >= 4) ? 1 : 0);
		Gain.Value = channelTuning.Gain;
		Sensitivity.Value = channelTuning.Sensitivity;
		Threshold.Value = channelTuning.Threshold;
		bool flag = index >= 4 && !linear;
		TriggerPanel.Visibility = ((!flag) ? Visibility.Collapsed : Visibility.Visible);
		LinearTriggerPanel.Visibility = ((index < 4 || !linearEffects) ? Visibility.Collapsed : Visibility.Visible);
		Gain.Parent.SetCurrentValue(UIElement.VisibilityProperty, flag ? Visibility.Collapsed : Visibility.Visible);
		TrgBase.Value = channelTuning.Base;
		TrgKick.Value = channelTuning.Kick;
		TrgStart.Value = channelTuning.Start;
		TrgFrequency.Value = channelTuning.Frequency;
		LinearTravel.Value = channelTuning.Travel;
		if (channelTuning.Curve is { Length: FrequencyCurve.BandCount } curve)
		{
			Curve.SetValues(curve, enabled: true, channelTuning.Points);
		}
		else
		{
			Curve.SetValues(SuggestedCurve(index), enabled: false);
		}
		loading = false;
		RefreshState(index);
	}

	private void RefreshState(int index)
	{
		ResetChannel.IsEnabled = overrides[index] is not null;
		Button resetCurve = ResetCurve;
		resetCurve.IsEnabled = overrides[index]?.Curve is { Length: FrequencyCurve.BandCount };
		ChannelState.Text = (ResetChannel.IsEnabled ? "当前通道独立设置" : "当前通道跟随主界面");
		CurveState.Text = (ResetCurve.IsEnabled ? "已设置自定义曲线" : "沿用原有频段，拖动任一点启用自定义");
	}

	private ChannelTuning Read(int[]? curve)
	{
		return new ChannelTuning((int)Gain.Value, (int)Sensitivity.Value, (int)Threshold.Value, curve, (int)TrgBase.Value, (int)TrgKick.Value, (int)TrgStart.Value, (int)TrgFrequency.Value, (curve == null) ? null : Curve.GetPoints(), (int)LinearTravel.Value);
	}

	private void Commit(int[]? curve)
	{
		if (ChannelPicker?.SelectedItem is Choice choice)
		{
			overrides[choice.Index] = Read(curve ?? overrides[choice.Index]?.Curve);
			RefreshState(choice.Index);
			changed();
		}
	}

	private void ScalarChanged(object sender, RoutedPropertyChangedEventArgs<double> args)
	{
		if (!loading)
		{
			Commit(null);
		}
	}

	private void TriggerChanged(object sender, RoutedPropertyChangedEventArgs<double> args)
	{
		if (!loading)
		{
			Commit(null);
		}
	}

	private void OnCurveEdited(int[] values)
	{
		if (ChannelPicker.SelectedItem is Choice choice)
		{
			overrides[choice.Index] = Read(values);
			RefreshState(choice.Index);
			changed();
		}
	}

	private void RestoreCurve(object sender, RoutedEventArgs args)
	{
		if (ChannelPicker.SelectedItem is Choice choice)
		{
			ChannelTuning channelTuning = Read(null);
			overrides[choice.Index] = ((channelTuning == common[choice.Index]) ? null : channelTuning);
			Curve.SetValues(SuggestedCurve(choice.Index), enabled: false);
			RefreshState(choice.Index);
			changed();
		}
	}

	private void RestoreChannel(object sender, RoutedEventArgs args)
	{
		if (ChannelPicker.SelectedItem is Choice choice)
		{
			overrides[choice.Index] = null;
			LoadChannel(choice.Index);
			changed();
		}
	}
}
