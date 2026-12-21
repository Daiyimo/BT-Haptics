// SPDX-License-Identifier: GPL-3.0-only
using System.Runtime.InteropServices;

namespace BT_Haptics.Web.Tests;

public sealed class DesktopTrayTests
{
    private sealed class InteractiveFactAttribute : FactAttribute
    {
        public InteractiveFactAttribute()
        {
            if (Environment.GetEnvironmentVariable("BT_HAPTICS_TEST_TRAY") != "1")
                Skip = "Requires an interactive Windows desktop with Explorer running.";
        }
    }

    [Fact]
    public void MissingPageStatusGuidesToTheOpenButtonsWithoutLeakingTheToken()
    {
        Assert.Contains("打开配置页面", DesktopLauncher.PageNotReachedStatus);
        Assert.Contains("用 Edge 打开", DesktopLauncher.PageNotReachedStatus);
        Assert.DoesNotContain("复制", DesktopLauncher.PageNotReachedStatus);
        Assert.DoesNotContain("bth-token", DesktopLauncher.PageNotReachedStatus);
    }

    [InteractiveFact]
    public async Task ExplorerRegistersThenRemovesTheTrayIcon()
    {
        await using var studio = new StudioService();
        var result = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var thread = new Thread(() =>
        {
            try
            {
                TrayId id;
                const string url = "http://127.0.0.1:18821/release/";
                using (var launcher = new DesktopLauncher(url, ApiToken.OpenUrl(url, "test-token"), studio, noBrowser: true))
                {
                    id = new TrayId { Size = (uint)Marshal.SizeOf<TrayId>(), Window = launcher.Handle, Id = 1 };
                    Assert.True(SpinWait.SpinUntil(() =>
                    {
                        Application.DoEvents();
                        return Shell_NotifyIconGetRect(ref id, out _) >= 0;
                    }, TimeSpan.FromSeconds(7)), "Explorer did not report a tray icon for DesktopLauncher.");
                    Assert.False(launcher.Visible);
                    bool opened = false, recovered = false, exited = false;
                    using var menu = new TrayMenu(launcher.Icon!, () => opened = true, () => recovered = true, () => exited = true);
                    var actions = menu.Items.OfType<ToolStripMenuItem>().ToArray();
                    Assert.Equal(["打开配置页面", "重启 USB 接收器（UAC 授权）…", "退出"], actions.Select(item => item.Text));
                    actions[0].PerformClick();
                    Assert.True(opened && !exited);
                    actions[1].PerformClick();
                    Assert.True(recovered && !exited);
                    actions[2].PerformClick();
                    Assert.True(exited);
                }
                Assert.True(Shell_NotifyIconGetRect(ref id, out _) < 0);
                result.SetResult();
            }
            catch (Exception error) { result.SetException(error); }
        }) { IsBackground = true };
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        await result.Task.WaitAsync(TimeSpan.FromSeconds(15));
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct TrayId
    {
        public uint Size;
        public IntPtr Window;
        public uint Id;
        public Guid ItemGuid;
    }

    [DllImport("shell32.dll")]
    private static extern int Shell_NotifyIconGetRect(ref TrayId id, out System.Drawing.Rectangle bounds);
}
