using System;
using System.ComponentModel;
using System.Drawing;
using System.IO;
using System.Windows;
using System.Windows.Forms;

namespace KP70Studio;

public partial class MainWindow
{
	private NotifyIcon? tray;

	private string closeAction = "ask";

	private bool forceExit;

	private ToolStripMenuItem? behaviorAsk;

	private ToolStripMenuItem? behaviorTray;

	private ToolStripMenuItem? behaviorExit;

	private void SetupTray()
	{
		Stream? stream = System.Windows.Application.GetResourceStream(new Uri("tray.ico", UriKind.Relative))?.Stream;
		tray = new NotifyIcon
		{
			Icon = ((stream == null) ? SystemIcons.Application : new Icon(stream)),
			Visible = true,
			Text = base.Title
		};
		ContextMenuStrip contextMenuStrip = new ContextMenuStrip();
		contextMenuStrip.Items.Add("显示", null, delegate
		{
			RestoreFromTray();
		});
		ToolStripMenuItem toolStripMenuItem = new ToolStripMenuItem("关闭按钮行为");
		behaviorAsk = new ToolStripMenuItem("每次询问")
		{
			CheckOnClick = false
		};
		behaviorTray = new ToolStripMenuItem("最小化到托盘")
		{
			CheckOnClick = false
		};
		behaviorExit = new ToolStripMenuItem("直接退出")
		{
			CheckOnClick = false
		};
		behaviorAsk.Click += delegate
		{
			SetCloseAction("ask");
		};
		behaviorTray.Click += delegate
		{
			SetCloseAction("tray");
		};
		behaviorExit.Click += delegate
		{
			SetCloseAction("exit");
		};
		toolStripMenuItem.DropDownItems.Add(behaviorAsk);
		toolStripMenuItem.DropDownItems.Add(behaviorTray);
		toolStripMenuItem.DropDownItems.Add(behaviorExit);
		contextMenuStrip.Items.Add(toolStripMenuItem);
		contextMenuStrip.Items.Add(new ToolStripSeparator());
		contextMenuStrip.Items.Add("退出", null, delegate
		{
			forceExit = true;
			Close();
		});
		tray.ContextMenuStrip = contextMenuStrip;
		tray.DoubleClick += delegate
		{
			RestoreFromTray();
		};
		SyncBehaviorMenu();
	}

	private void SetCloseAction(string value)
	{
		closeAction = value;
		SyncBehaviorMenu();
		SaveAppOptions();
	}

	private void SyncBehaviorMenu()
	{
		if (behaviorAsk != null)
		{
			behaviorAsk.Checked = closeAction == "ask";
			if (behaviorTray is not null) behaviorTray.Checked = closeAction == "tray";
			if (behaviorExit is not null) behaviorExit.Checked = closeAction == "exit";
		}
	}

	private void HideToTray()
	{
		Hide();
	}

	internal void RestoreFromTray()
	{
		Show();
		base.WindowState = WindowState.Normal;
		Activate();
	}

	private (string Action, bool Remember) AskCloseAction()
	{
		ClosePrompt closePrompt = new ClosePrompt
		{
			Owner = this
		};
		closePrompt.ShowDialog();
		return (Action: (closePrompt.DialogResult == true) ? closePrompt.Choice : "cancel", Remember: closePrompt.Remember);
	}

	private void OnClosing(object? sender, CancelEventArgs args)
	{
		if (managingDriver || switchingMode)
		{
			args.Cancel = true;
		}
		else
		{
			if (!persistProfile)
			{
				return;
			}
			string text = ((forceExit || closing) ? "exit" : closeAction);
			if (text == "ask")
			{
				bool flag;
				(text, flag) = AskCloseAction();
				if (flag)
				{
					bool flag2 = ((text == "exit" || text == "tray") ? true : false);
					flag = flag2;
				}
				if (flag)
				{
					SetCloseAction(text);
				}
			}
			if (text != "exit")
			{
				args.Cancel = true;
				if (text == "tray")
				{
					if (!SaveProfile())
					{
						System.Windows.MessageBox.Show(this, "配置保存失败，请重试。", "保存失败");
						return;
					}
					SaveDsProfile();
					HideToTray();
				}
			}
			else if (worker != null)
			{
				if (!SaveProfile())
				{
					args.Cancel = true;
					System.Windows.MessageBox.Show(this, "配置保存失败，请重试。", "保存失败");
					return;
				}
				SaveDsProfile();
				args.Cancel = (closing = true);
				StopWorker();
			}
			else
			{
				if (!SaveProfile())
				{
					args.Cancel = true;
					System.Windows.MessageBox.Show(this, "配置保存失败，请重试。", "保存失败");
					return;
				}
				SaveDsProfile();
			}
		}
	}
}
