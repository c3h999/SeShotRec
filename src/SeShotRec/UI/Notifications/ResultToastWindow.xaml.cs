using System.Diagnostics;
using System.Windows;
using System.Windows.Media;
using System.Windows.Threading;
using SeShotRec.Core.Models;
using SeShotRec.Platform;

namespace SeShotRec.UI.Notifications;

public partial class ResultToastWindow : Window
{
    private static readonly SolidColorBrush VideoFg = Freeze(Color.FromRgb(0xEA, 0x7A, 0x86));
    private static readonly SolidColorBrush VideoBg = Freeze(Color.FromArgb(0x26, 0xD9, 0x4E, 0x5D));
    private static readonly SolidColorBrush VideoBorder = Freeze(Color.FromArgb(0x44, 0xD9, 0x4E, 0x5D));

    private static readonly SolidColorBrush ShotFg = Freeze(Color.FromRgb(0xE2, 0xE5, 0xEC));
    private static readonly SolidColorBrush ShotBg = Freeze(Color.FromRgb(0x2A, 0x2D, 0x35));
    private static readonly SolidColorBrush ShotBorder = Freeze(Color.FromRgb(0x45, 0x4A, 0x57));

    private static readonly SolidColorBrush WarnFg = Freeze(Color.FromRgb(0xE5, 0xB3, 0x5C));
    private static readonly SolidColorBrush WarnBg = Freeze(Color.FromArgb(0x26, 0xD9, 0x9B, 0x38));
    private static readonly SolidColorBrush WarnBorder = Freeze(Color.FromArgb(0x44, 0xD9, 0x9B, 0x38));

    private static readonly SolidColorBrush OkFg = Freeze(Color.FromRgb(0x7D, 0xD3, 0xB0));
    private static readonly SolidColorBrush OkBg = Freeze(Color.FromArgb(0x26, 0x4B, 0xA8, 0x86));
    private static readonly SolidColorBrush OkBorder = Freeze(Color.FromArgb(0x44, 0x4B, 0xA8, 0x86));

    private readonly string? _filePath;
    private readonly DisplayService _displayService;
    private readonly DispatcherTimer _closeTimer;

    public ResultToastWindow(string title, string subtitle, DisplayService displayService, string? filePath = null)
    {
        InitializeComponent();
        _filePath = filePath;
        _displayService = displayService;

        TitleText.Text = title;
        SubtitleText.Text = subtitle;
        ConfigureBadgeIcon(title, filePath);

        if (string.IsNullOrWhiteSpace(filePath) || !File.Exists(filePath))
        {
            ActionsPanel.Visibility = Visibility.Collapsed;
        }

        _closeTimer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(5.5) };
        _closeTimer.Tick += (_, _) =>
        {
            _closeTimer.Stop();
            Close();
        };

        SourceInitialized += (_, _) =>
        {
            WindowExclusionHelper.HideFromAltTab(this);
            WindowExclusionHelper.SetExcludedFromCapture(this, true);
        };

        Loaded += (_, _) =>
        {
            PositionOnActiveMonitor();
            _closeTimer.Start();
        };

        Closed += (_, _) => _closeTimer.Stop();
    }

    private void PositionOnActiveMonitor()
    {
        CaptureRegion workPx = _displayService.GetCurrentMonitorWorkArea();
        var dpi = VisualTreeHelper.GetDpi(this);
        int wPx = (int)Math.Round(ActualWidth * dpi.DpiScaleX);
        int hPx = (int)Math.Round(ActualHeight * dpi.DpiScaleY);

        int x = workPx.Right - wPx - 10;
        int y = workPx.Bottom - hPx - 10;
        WindowExclusionHelper.SetPhysicalPosition(this, x, y);
    }

    private void ConfigureBadgeIcon(string title, string? filePath)
    {
        string ext = string.IsNullOrEmpty(filePath) ? string.Empty : Path.GetExtension(filePath).ToLowerInvariant();
        if (ext == ".mp4" || title.Contains("Видео", StringComparison.OrdinalIgnoreCase))
        {
            BadgeIcon.Kind = "film";
            BadgeIcon.Foreground = VideoFg;
            IconBadge.Background = VideoBg;
            IconBadge.BorderBrush = VideoBorder;
        }
        else if (title.Contains("Скриншот", StringComparison.OrdinalIgnoreCase))
        {
            BadgeIcon.Kind = "camera";
            BadgeIcon.Foreground = ShotFg;
            IconBadge.Background = ShotBg;
            IconBadge.BorderBrush = ShotBorder;
        }
        else if (title.Contains("Ошибка", StringComparison.OrdinalIgnoreCase) || title.Contains("Предупреждение", StringComparison.OrdinalIgnoreCase) || title.Contains("прервана", StringComparison.OrdinalIgnoreCase))
        {
            BadgeIcon.Kind = "alert-circle";
            BadgeIcon.Foreground = WarnFg;
            IconBadge.Background = WarnBg;
            IconBadge.BorderBrush = WarnBorder;
        }
        else
        {
            BadgeIcon.Kind = "check";
            BadgeIcon.Foreground = OkFg;
            IconBadge.Background = OkBg;
            IconBadge.BorderBrush = OkBorder;
        }
    }

    private static SolidColorBrush Freeze(Color c)
    {
        var b = new SolidColorBrush(c);
        b.Freeze();
        return b;
    }

    private void Window_MouseEnter(object sender, System.Windows.Input.MouseEventArgs e) => _closeTimer.Stop();
    private void Window_MouseLeave(object sender, System.Windows.Input.MouseEventArgs e) => _closeTimer.Start();

    private void OpenFileButton_Click(object sender, RoutedEventArgs e)
    {
        if (string.IsNullOrWhiteSpace(_filePath) || !File.Exists(_filePath)) return;
        string ext = Path.GetExtension(_filePath).ToLowerInvariant();
        if (ext is not (".png" or ".jpg" or ".jpeg" or ".mp4")) return;
        try
        {
            Process.Start(new ProcessStartInfo(_filePath!) { UseShellExecute = true });
        }
        catch { }
        Close();
    }

    private void OpenFolderButton_Click(object sender, RoutedEventArgs e)
    {
        if (string.IsNullOrWhiteSpace(_filePath)) return;
        try
        {
            var psi = new ProcessStartInfo("explorer.exe") { UseShellExecute = false };
            psi.ArgumentList.Add("/select,");
            psi.ArgumentList.Add(_filePath);
            Process.Start(psi);
        }
        catch { }
        Close();
    }

    private void CopyFileButton_Click(object sender, RoutedEventArgs e)
    {
        if (string.IsNullOrWhiteSpace(_filePath)) return;
        try
        {
            ClipboardService.CopyFile(_filePath);
            CopyBtnIcon.Kind = "check";
            CopyBtnIcon.Foreground = OkFg;
            CopyBtnLabel.Text = "Скопировано";
        }
        catch { }
    }

    private void CloseButton_Click(object sender, RoutedEventArgs e) => Close();
}
