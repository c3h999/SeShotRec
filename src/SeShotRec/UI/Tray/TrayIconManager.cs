using System.Drawing;
using System.Drawing.Drawing2D;
using SeShotRec.Platform;
using WinForms = System.Windows.Forms;

namespace SeShotRec.UI.Tray;

public sealed class TrayIconManager : IDisposable
{
    private readonly DisplayService _displayService;
    private readonly WinForms.NotifyIcon _notifyIcon;
    private readonly Icon _idleIcon;
    private readonly Icon _recordingIcon;
    private readonly Icon _pausedIcon;
    private TrayMenuWindow? _activeMenu;
    private bool _disposed;

    public event Action? CaptureRequested;
    public event Action? RecordFullscreenRequested;
    public event Action? OpenScreenshotsFolderRequested;
    public event Action? OpenVideosFolderRequested;
    public event Action? SettingsRequested;
    public event Action? ExitRequested;

    public TrayIconManager(DisplayService displayService)
    {
        _displayService = displayService;
        _idleIcon = CreateAppIcon(recording: false, paused: false);
        _recordingIcon = CreateAppIcon(recording: true, paused: false);
        _pausedIcon = CreateAppIcon(recording: false, paused: true);

        _notifyIcon = new WinForms.NotifyIcon
        {
            Icon = _idleIcon,
            Text = "SeShotRec — Скриншоты и запись экрана",
            Visible = true
        };

        _notifyIcon.MouseUp += (_, e) =>
        {
            if (e.Button == WinForms.MouseButtons.Left)
            {
                CloseMenuIfOpen();
                CaptureRequested?.Invoke();
            }
            else if (e.Button == WinForms.MouseButtons.Right)
            {
                ShowWpfContextMenu();
            }
        };
    }

    private void ShowWpfContextMenu()
    {
        CloseMenuIfOpen();

        var menu = new TrayMenuWindow(_displayService);
        menu.CaptureSelected += () => CaptureRequested?.Invoke();
        menu.RecordFullscreenSelected += () => RecordFullscreenRequested?.Invoke();
        menu.OpenScreenshotsSelected += () => OpenScreenshotsFolderRequested?.Invoke();
        menu.OpenVideosSelected += () => OpenVideosFolderRequested?.Invoke();
        menu.SettingsSelected += () => SettingsRequested?.Invoke();
        menu.ExitSelected += () => ExitRequested?.Invoke();
        menu.Closed += (_, _) =>
        {
            if (ReferenceEquals(_activeMenu, menu))
                _activeMenu = null;
        };

        _activeMenu = menu;
        menu.Show();
    }

    private void CloseMenuIfOpen()
    {
        if (_activeMenu is null) return;
        try { _activeMenu.Close(); } catch { }
        _activeMenu = null;
    }

    public void SetState(bool isRecording, bool isPaused)
    {
        if (isRecording)
        {
            _notifyIcon.Icon = isPaused ? _pausedIcon : _recordingIcon;
            _notifyIcon.Text = isPaused ? "SeShotRec — Запись на паузе" : "SeShotRec — Идёт запись видео";
        }
        else
        {
            _notifyIcon.Icon = _idleIcon;
            _notifyIcon.Text = "SeShotRec — Скриншоты и запись экрана";
        }
    }

    public void ShowBalloon(string title, string message, WinForms.ToolTipIcon icon = WinForms.ToolTipIcon.Info)
    {
        _notifyIcon.ShowBalloonTip(3500, title, message, icon);
    }

    private static Icon CreateAppIcon(bool recording, bool paused)
    {
        using var bmp = new Bitmap(32, 32, System.Drawing.Imaging.PixelFormat.Format32bppArgb);
        using (Graphics g = Graphics.FromImage(bmp))
        {
            g.SmoothingMode = SmoothingMode.AntiAlias;
            g.InterpolationMode = InterpolationMode.HighQualityBicubic;
            g.PixelOffsetMode = PixelOffsetMode.HighQuality;
            g.Clear(Color.Transparent);

            using Bitmap? logo = LoadLogoBitmap();
            if (logo is not null)
            {
                g.DrawImage(logo, new Rectangle(0, 0, 32, 32));
            }
            else
            {
                var rect = new Rectangle(2, 2, 28, 28);
                using var bgBrush = new LinearGradientBrush(rect, Color.FromArgb(46, 49, 57), Color.FromArgb(24, 26, 32), 45f);
                using var path = RoundedRect(rect, 8);
                g.FillPath(bgBrush, path);
            }

            // Status overlay badge in bottom-right corner when recording or paused
            if (recording || paused)
            {
                Color badgeColor = paused
                    ? Color.FromArgb(235, 168, 52)
                    : Color.FromArgb(232, 72, 88);

                using var rimBrush = new SolidBrush(Color.FromArgb(20, 21, 24));
                g.FillEllipse(rimBrush, 18f, 18f, 13.5f, 13.5f);

                using var dotBrush = new SolidBrush(badgeColor);
                g.FillEllipse(dotBrush, 20f, 20f, 9.5f, 9.5f);
            }
        }

        IntPtr hIcon = bmp.GetHicon();
        try
        {
            using var temp = Icon.FromHandle(hIcon);
            return (Icon)temp.Clone();
        }
        finally
        {
            DestroyIcon(hIcon);
        }
    }

    private static Bitmap? LoadLogoBitmap()
    {
        try
        {
            var res = System.Windows.Application.GetResourceStream(new Uri("pack://application:,,,/Assets/SeShotRec-logo.png"));
            if (res?.Stream is not null)
            {
                using Stream s = res.Stream;
                return new Bitmap(s);
            }
        }
        catch { }
        return null;
    }

    private static GraphicsPath RoundedRect(Rectangle rect, int radius)
    {
        int d = radius * 2;
        var path = new GraphicsPath();
        path.AddArc(rect.X, rect.Y, d, d, 180, 90);
        path.AddArc(rect.Right - d, rect.Y, d, d, 270, 90);
        path.AddArc(rect.Right - d, rect.Bottom - d, d, d, 0, 90);
        path.AddArc(rect.X, rect.Bottom - d, d, d, 90, 90);
        path.CloseFigure();
        return path;
    }

    [System.Runtime.InteropServices.DllImport("user32.dll", SetLastError = true)]
    private static extern bool DestroyIcon(IntPtr hIcon);

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        CloseMenuIfOpen();
        _notifyIcon.Visible = false;
        _notifyIcon.Dispose();
        _idleIcon.Dispose();
        _recordingIcon.Dispose();
        _pausedIcon.Dispose();
    }
}
