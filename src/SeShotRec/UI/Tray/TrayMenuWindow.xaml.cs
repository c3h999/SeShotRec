using System.Windows;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using SeShotRec.Core.Models;
using SeShotRec.Platform;

namespace SeShotRec.UI.Tray;

public partial class TrayMenuWindow : Window
{
    private readonly DisplayService _displayService;
    private bool _closing;

    public event Action? CaptureSelected;
    public event Action? RecordFullscreenSelected;
    public event Action? OpenScreenshotsSelected;
    public event Action? OpenVideosSelected;
    public event Action? SettingsSelected;
    public event Action? ExitSelected;

    public TrayMenuWindow(DisplayService displayService)
    {
        InitializeComponent();
        _displayService = displayService;

        SourceInitialized += (_, _) =>
        {
            WindowExclusionHelper.HideFromAltTab(this);
            WindowExclusionHelper.SetExcludedFromCapture(this, true);
        };

        Loaded += (_, _) =>
        {
            PositionNearCursor();
            IntPtr hwnd = new WindowInteropHelper(this).Handle;
            if (hwnd != IntPtr.Zero)
            {
                Win32Native.SetForegroundWindow(hwnd);
            }
            Activate();
            Focus();
        };
    }

    private void PositionNearCursor()
    {
        Win32Native.GetCursorPos(out var cursorPx);
        CaptureRegion workPx = _displayService.GetMonitorWorkAreaAt(cursorPx.X, cursorPx.Y);

        var dpi = VisualTreeHelper.GetDpi(this);
        int wPx = (int)Math.Round(ActualWidth * dpi.DpiScaleX);
        int hPx = (int)Math.Round(ActualHeight * dpi.DpiScaleY);

        int x = cursorPx.X - wPx + 24;
        int y = cursorPx.Y - hPx + 6;

        if (x + wPx > workPx.Right + 6) x = workPx.Right - wPx + 6;
        if (x < workPx.X - 6) x = workPx.X - 6;
        if (y < workPx.Y - 6) y = cursorPx.Y - 6;
        if (y + hPx > workPx.Bottom + 6) y = workPx.Bottom - hPx + 6;

        WindowExclusionHelper.SetPhysicalPosition(this, x, y);
    }

    private void SafeClose(Action? followUp = null)
    {
        if (_closing) return;
        _closing = true;
        Close();
        if (followUp is not null)
        {
            Application.Current.Dispatcher.BeginInvoke(followUp);
        }
    }

    private void Window_Deactivated(object? sender, EventArgs e) => SafeClose();

    private void Window_KeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Escape)
        {
            SafeClose();
            e.Handled = true;
        }
    }

    private void Capture_Click(object sender, RoutedEventArgs e) => SafeClose(CaptureSelected);
    private void RecordFullscreen_Click(object sender, RoutedEventArgs e) => SafeClose(RecordFullscreenSelected);
    private void OpenScreenshots_Click(object sender, RoutedEventArgs e) => SafeClose(OpenScreenshotsSelected);
    private void OpenVideos_Click(object sender, RoutedEventArgs e) => SafeClose(OpenVideosSelected);
    private void Settings_Click(object sender, RoutedEventArgs e) => SafeClose(SettingsSelected);
    private void Exit_Click(object sender, RoutedEventArgs e) => SafeClose(ExitSelected);
}
