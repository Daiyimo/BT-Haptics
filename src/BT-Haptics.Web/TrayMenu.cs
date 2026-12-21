// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Daiyimo
using System.ComponentModel;
using System.Drawing.Drawing2D;
using System.Runtime.InteropServices;
using System.Windows.Forms;

namespace KP70Studio.Web;

internal sealed class TrayMenu : ContextMenuStrip
{
    private const uint CornerPreference = 33;
    private const int RoundCorners = 2;

    private readonly MenuRenderer menuRenderer;
    private bool nativeCorners;

    public TrayMenu(Icon icon, Action open, Action reconnect, Action exit)
    {
        ShowImageMargin = false;
        ShowCheckMargin = false;
        DropShadowEnabled = true;
        AutoSize = false;
        AccessibleName = "BT Haptics 托盘菜单";

        menuRenderer = new MenuRenderer(this, icon);
        Renderer = menuRenderer;
        Items.AddRange([
            new ToolStripLabel("BT Haptics") { AccessibleName = "BT Haptics 本地配置服务" },
            new ToolStripSeparator(),
            new ToolStripMenuItem("打开配置页面", null, (_, _) => open()),
            new ToolStripMenuItem("重启 USB 接收器（UAC 授权）…", null, (_, _) => reconnect()),
            new ToolStripSeparator(),
            new ToolStripMenuItem("退出", null, (_, _) => exit())
        ]);
        ApplyLayout();
    }

    protected override void OnHandleCreated(EventArgs e)
    {
        base.OnHandleCreated(e);
        int preference = RoundCorners;
        nativeCorners = OperatingSystem.IsWindowsVersionAtLeast(10, 0, 22000)
            && DwmSetWindowAttribute(Handle, CornerPreference, ref preference, sizeof(int)) >= 0;
        UpdateOutline();
    }

    protected override void OnOpening(CancelEventArgs e)
    {
        ApplyLayout();
        base.OnOpening(e);
    }

    protected override void OnSizeChanged(EventArgs e)
    {
        base.OnSizeChanged(e);
        UpdateOutline();
    }

    protected override void Dispose(bool disposing)
    {
        base.Dispose(disposing);
        if (disposing)
            menuRenderer.Dispose();
    }

    private void ApplyLayout()
    {
        int Scale(int value) => LogicalToDeviceUnits(value);
        int width = Scale(224);
        Padding = new Padding(Scale(7), Scale(6), Scale(7), Scale(6));

        int height = Padding.Vertical;
        foreach (ToolStripItem item in Items)
        {
            int rowHeight = Scale(item switch
            {
                ToolStripLabel => 49,
                ToolStripSeparator => 9,
                _ => 37
            });
            item.AutoSize = false;
            item.Margin = Padding.Empty;
            item.Size = new Size(width, rowHeight);
            height += rowHeight;
        }
        Size = new Size(width + Padding.Horizontal, height);
    }

    private void UpdateOutline()
    {
        if (!IsHandleCreated || ClientSize.Width < 2 || ClientSize.Height < 2) return;
        if (nativeCorners)
        {
            Region = null;
            return;
        }

        using GraphicsPath outline = RoundedRectangle(ClientRectangle, LogicalToDeviceUnits(10));
        Region = new Region(outline);
    }

    private static GraphicsPath RoundedRectangle(Rectangle bounds, int radius)
    {
        int diameter = Math.Min(radius * 2, Math.Min(bounds.Width, bounds.Height));
        var path = new GraphicsPath();
        path.AddArc(bounds.Left, bounds.Top, diameter, diameter, 180, 90);
        path.AddArc(bounds.Right - diameter, bounds.Top, diameter, diameter, 270, 90);
        path.AddArc(bounds.Right - diameter, bounds.Bottom - diameter, diameter, diameter, 0, 90);
        path.AddArc(bounds.Left, bounds.Bottom - diameter, diameter, diameter, 90, 90);
        path.CloseFigure();
        return path;
    }

    [DllImport("dwmapi.dll")]
    private static extern int DwmSetWindowAttribute(IntPtr window, uint attribute, ref int value, uint size);

    private sealed class MenuRenderer(TrayMenu menu, Icon icon) : ToolStripRenderer, IDisposable
    {
        private static readonly Color Ink = Color.FromArgb(38, 30, 37);
        private static readonly Color Secondary = Color.FromArgb(106, 96, 105);
        private static readonly Color Divider = Color.FromArgb(235, 230, 235);
        private static readonly Color Hover = Color.FromArgb(248, 236, 239);
        private static readonly Color SelectedInk = Color.FromArgb(145, 41, 69);
        private const TextFormatFlags TextFlags = TextFormatFlags.SingleLine | TextFormatFlags.NoPadding
            | TextFormatFlags.NoPrefix | TextFormatFlags.VerticalCenter | TextFormatFlags.EndEllipsis;

        private readonly Font title = new("Segoe UI", 10.5f, FontStyle.Bold);
        private readonly Font caption = new("Segoe UI", 9f);
        private readonly Font action = new("Segoe UI", 10.5f);

        private int Scale(int value) => menu.LogicalToDeviceUnits(value);

        protected override void OnRenderToolStripBackground(ToolStripRenderEventArgs e) =>
            e.Graphics.Clear(SystemInformation.HighContrast ? SystemColors.Menu : Color.White);

        protected override void OnRenderMenuItemBackground(ToolStripItemRenderEventArgs e)
        {
            if (!e.Item.Selected && !e.Item.Pressed) return;

            var row = new Rectangle(Point.Empty, e.Item.Size);
            row.Inflate(-Scale(5), -Scale(2));
            e.Graphics.SmoothingMode = SmoothingMode.AntiAlias;
            using GraphicsPath shape = RoundedRectangle(row, Scale(7));
            using var brush = new SolidBrush(SystemInformation.HighContrast ? SystemColors.Highlight : Hover);
            e.Graphics.FillPath(brush, shape);
        }

        protected override void OnRenderSeparator(ToolStripSeparatorRenderEventArgs e)
        {
            using var pen = new Pen(SystemInformation.HighContrast ? SystemColors.MenuText : Divider);
            int inset = Scale(10);
            int center = e.Item.Height / 2;
            e.Graphics.DrawLine(pen, inset, center, e.Item.Width - inset - 1, center);
        }

        protected override void OnRenderItemText(ToolStripItemTextRenderEventArgs e)
        {
            bool highContrast = SystemInformation.HighContrast;
            Color normal = highContrast ? SystemColors.MenuText : Ink;
            if (e.Item is ToolStripLabel)
            {
                e.Graphics.DrawIcon(icon, new Rectangle(Scale(10), Scale(8), Scale(32), Scale(32)));
                int left = Scale(51);
                int width = e.Item.Width - left - Scale(10);
                TextRenderer.DrawText(e.Graphics, e.Text, title, new Rectangle(left, Scale(5), width, Scale(21)), normal, TextFlags);
                TextRenderer.DrawText(e.Graphics, "本地配置服务", caption,
                    new Rectangle(left, Scale(26), width, Scale(18)), highContrast ? SystemColors.MenuText : Secondary, TextFlags);
                return;
            }

            int inset = Scale(13);
            Color selected = highContrast ? SystemColors.HighlightText : SelectedInk;
            var row = new Rectangle(inset, 0, e.Item.Width - inset * 2, e.Item.Height);
            TextRenderer.DrawText(e.Graphics, e.Text, action, row, e.Item.Selected ? selected : normal, TextFlags);
        }

        public void Dispose()
        {
            title.Dispose();
            caption.Dispose();
            action.Dispose();
        }
    }
}
