using System;
using System.Windows;
using System.Windows.Controls;

namespace KP70Studio;

public partial class ClosePrompt : Window
{
	internal string Choice { get; private set; } = "tray";

	internal bool Remember => RememberBox.IsChecked == true;

	internal ClosePrompt()
	{
		InitializeComponent();
		MinimizeButton.Click += delegate
		{
			Choice = "tray";
			base.DialogResult = true;
		};
		ExitButton.Click += delegate
		{
			Choice = "exit";
			base.DialogResult = true;
		};
	}
}
