// SPDX-License-Identifier: GPL-3.0-only
using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using KP70Studio.Core;

namespace KP70Studio.Web;

// The window stays hidden during a normal launch. If the shell cannot open
// the page, keep the address and Exit available even without a working tray.
internal sealed class DesktopLauncher : Form
{
    private const int TrayMessage = 0x8001;
    internal const string PageNotReachedStatus = "未收到浏览器访问。请点击“打开配置页面”或“用 Edge 打开”。";
    private static readonly uint TaskbarCreated = RegisterWindowMessageW("TaskbarCreated");
    private readonly string url;
    private readonly string openUrl;
    private readonly StudioService studio;
    private bool unattended;
    private readonly TrayMenu menu;
    private readonly Icon appIcon;
    private readonly System.Windows.Forms.Timer retry = new() { Interval = 2000 };
    private readonly System.Windows.Forms.Timer pageCheck = new() { Interval = 8000 };
    private readonly Label status = new() { AutoSize = true, Location = new(16, 17) };
    private int retries, visits;
    private bool registered, exiting, tryingEdge;

    public DesktopLauncher(string url, string openUrl, StudioService studio, bool noBrowser)
    {
        this.url = url;
        this.openUrl = openUrl;
        this.studio = studio;
        unattended = noBrowser;
        using var stream = Launcher.OpenIconStream();
        Icon = appIcon = new Icon(stream);
        menu = new TrayMenu(appIcon, RequestOpen, RecoverReceiver, ExitService);
        Text = $"BT-Haptics {LauncherIdentity.Version} · 本地配置服务";
        StartPosition = FormStartPosition.CenterScreen;
        FormBorderStyle = FormBorderStyle.FixedDialog;
        MaximizeBox = false;
        ClientSize = new(410, 135);
        var address = new TextBox { ReadOnly = true, Text = url, Location = new(16, 45), Width = 378 };
        var open = new Button { Text = "打开配置页面", Location = new(16, 87), Size = new(124, 31) };
        var edge = new Button { Text = "用 Edge 打开", Location = new(147, 87), Size = new(124, 31) };
        var exit = new Button { Text = "退出程序", Location = new(278, 87), Size = new(116, 31) };
        open.Click += (_, _) => RequestOpen();
        edge.Click += (_, _) => Open("microsoft-edge:" + openUrl);
        exit.Click += (_, _) => ExitService();
        Controls.AddRange([status, address, open, edge, exit]);
        retry.Tick += (_, _) => RegisterTray();
        pageCheck.Tick += (_, _) =>
        {
            pageCheck.Stop();
            if (visits != WebApi.PageVisits)
            {
                Launcher.WriteError("Desktop browser reached the local configuration page.");
                if (registered) Hide();
            }
            else if (!tryingEdge && !exiting)
            {
                Launcher.WriteError("No page visit from the default browser. Trying Edge once.");
                Open("microsoft-edge:" + openUrl);
            }
            else if (!exiting) ShowStatus(PageNotReachedStatus);
        };
        RegisterTray();
    }

    public void RequestOpen()
    {
        try { BeginInvoke(() => Open(openUrl)); }
        catch (InvalidOperationException) when (IsDisposed || Disposing || !IsHandleCreated) { }
    }

    private void Open(string target)
    {
        // A second double-click also activates a --startup instance. Explorer
        // may not have been ready on login or may have dropped the icon since.
        unattended = false;
        retries = 0;
        RegisterTray();
        tryingEdge = target.StartsWith("microsoft-edge:", StringComparison.OrdinalIgnoreCase);
        visits = WebApi.PageVisits;
        pageCheck.Stop();
        pageCheck.Start();
        // A slow browser must not block the tray or prevent application exit.
        var thread = new Thread(() =>
        {
            try { Process.Start(new ProcessStartInfo(target) { UseShellExecute = true, Verb = "open" })?.Dispose(); }
            catch (Exception ex) when (ex is Win32Exception or InvalidOperationException)
            {
                Launcher.WriteError($"Browser launch failed ({ex.HResult:X8}).");
            }
        }) { IsBackground = true };
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
    }

    private void ShowStatus(string message)
    {
        Launcher.WriteError(message + " " + url);
        status.MaximumSize = new(ClientSize.Width - 32, 0);
        status.Text = message;
        int shift = Math.Max(0, status.Bottom + 10 - Controls.OfType<TextBox>().Single().Top);
        if (shift > 0)
        {
            ClientSize = new(ClientSize.Width, ClientSize.Height + shift);
            foreach (Control control in Controls)
                if (control != status) control.Top += shift;
        }
        Show();
        WindowState = FormWindowState.Normal;
        Activate();
    }

    private bool recovering;
    private async void RecoverReceiver()
    {
        if (exiting || recovering) return;
        recovering = true;
        const string caption = "重启 USB 接收器";
        try
        {
            if (!OperatingSystem.IsWindowsVersionAtLeast(10, 0, 19041))
                throw new InvalidOperationException("此功能需要 Windows 10 2004 或更新版本。");
            if (studio.Session.GetStatus().WorkerActive)
                throw new InvalidOperationException("请先在配置页停止触觉或 DS 兼容会话。");
            string target = ReceiverRecovery.Detect();
            if (MessageBox.Show($"请先按 Home 键唤醒手柄。若手柄仍无法连接，可尝试重启电脑端的 USB 接收器。此操作不能直接唤醒手柄。\n\n{target}\n\n连接到它的设备会短暂离线。此操作需要管理员权限，确认后 Windows 可能弹出 UAC 授权窗口。继续吗？",
                caption, MessageBoxButtons.YesNo, MessageBoxIcon.Question, MessageBoxDefaultButton.Button2) != DialogResult.Yes) return;
            await studio.RecoverReceiverAsync(() => ReceiverRecovery.RestartAsync(target));
            MessageBox.Show("Windows 已重启 USB 接收器。请按手柄的 Home 键，再到配置页刷新并确认连接。", caption);
        }
        catch (Win32Exception e) when (e.NativeErrorCode == 1223) { } // UAC cancelled
        catch (Exception e) { MessageBox.Show(e.Message, caption, MessageBoxButtons.OK, MessageBoxIcon.Warning); }
        finally { recovering = false; }
    }

    private async void ExitService()
    {
        if (exiting || recovering) return;
        if (studio.TryBeginShutdown()) { Application.ExitThread(); return; }

        // The bridge owns the virtual device until it exits. Keep pumping tray
        // messages while it clears the motors and restores an isolated pad.
        exiting = true;
        try
        {
            var session = studio.Session.GetStatus();
            if (session.WorkerActive) await studio.StopSessionAsync(session.SessionId);
            var started = Stopwatch.StartNew();
            while (!IsDisposed && !Disposing)
            {
                var current = studio.Session.GetStatus();
                if (current.SessionId != session.SessionId)
                    throw new InvalidOperationException("会话已切换，请确认当前会话后再退出。");
                if (!current.WorkerActive)
                {
                    if (current.State == "error") ShowStatus(current.Message);
                    else if (studio.TryBeginShutdown()) Application.ExitThread();
                    return;
                }
                if (started.Elapsed.TotalSeconds >= 50 || (current.State == "error" && started.Elapsed.TotalSeconds >= 3))
                    throw new InvalidOperationException("尚未确认桥接退出，请在配置页检查状态或从托盘重试退出。");
                await Task.Delay(150);
            }
        }
        catch (Exception ex) when (ex is InvalidOperationException or IOException or Win32Exception)
        {
            if (!IsDisposed && !Disposing) ShowStatus(ex.Message);
        }
        finally { exiting = false; }
    }

    protected override void OnFormClosing(FormClosingEventArgs e)
    {
        if (e.CloseReason == CloseReason.UserClosing)
        {
            e.Cancel = true;
            if (registered) Hide();
            else ExitService();
        }
        base.OnFormClosing(e);
    }

    // WinForms NotifyIcon does not expose failure of NIM_ADD. Keep the same
    // window and icon ID on retries and when Explorer recreates the taskbar.
    private void RegisterTray()
    {
        retry.Stop();
        var data = new TrayData
        {
            Size = (uint)Marshal.SizeOf<TrayData>(), Window = Handle, Id = 1,
            Flags = 7, Callback = TrayMessage, Icon = appIcon.Handle,
            Tip = $"BT-Haptics {LauncherIdentity.Version} · 本地配置服务"
        };
        registered = registered
            ? Shell_NotifyIconW(1, ref data) || Shell_NotifyIconW(0, ref data)
            : Shell_NotifyIconW(0, ref data) || Shell_NotifyIconW(1, ref data);
        if (registered) retries = 0;
        else if (++retries <= 3) retry.Start();
        else if (!unattended) ShowStatus("Windows 未能添加托盘图标。可在此打开配置页面或退出。");
        else Launcher.WriteError("Windows 未能添加托盘图标。");
    }

    protected override void WndProc(ref Message m)
    {
        if (m.Msg == TrayMessage)
        {
            if (m.LParam == 0x203) RequestOpen(); // WM_LBUTTONDBLCLK
            if (m.LParam == 0x205) // WM_RBUTTONUP
            {
                SetForegroundWindow(Handle);
                menu.Show(Cursor.Position);
            }
            return;
        }
        if (TaskbarCreated != 0 && m.Msg == TaskbarCreated && !Disposing)
        {
            retries = 0;
            RegisterTray();
        }
        base.WndProc(ref m);
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing && !IsDisposed)
        {
            retry.Dispose();
            pageCheck.Dispose();
            if (registered && IsHandleCreated)
            {
                var data = new TrayData { Size = (uint)Marshal.SizeOf<TrayData>(), Window = Handle, Id = 1 };
                Shell_NotifyIconW(2, ref data);
            }
            menu.Dispose();
            appIcon.Dispose();
        }
        base.Dispose(disposing);
    }

    // NOTIFYICONDATAW. Unused balloon and GUID fields are zero.
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct TrayData
    {
        public uint Size;
        public IntPtr Window;
        public uint Id, Flags, Callback;
        public IntPtr Icon;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string? Tip;
        public uint State, StateMask;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)] public string? Info;
        public uint Version;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)] public string? InfoTitle;
        public uint InfoFlags;
        public Guid ItemGuid;
        public IntPtr BalloonIcon;
    }

    [DllImport("shell32.dll", ExactSpelling = true)]
    private static extern bool Shell_NotifyIconW(uint operation, ref TrayData data);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern uint RegisterWindowMessageW(string name);
    [DllImport("user32.dll")]
    private static extern bool SetForegroundWindow(IntPtr window);
}
