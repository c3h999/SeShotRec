using System.Diagnostics;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Threading;
using SeShotRec.Core.Models;
using SeShotRec.Platform;

namespace SeShotRec.UI.Notifications;

public partial class ResultToastWindow : Window
{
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
            PlayEnterAnimation();
            _closeTimer.Start();
        };

        Closed += (_, _) => _closeTimer.Stop();
    }

    private void PlayEnterAnimation()
    {
        var ease = new CubicEase { EasingMode = EasingMode.EaseOut };

        if (!SystemParameters.ClientAreaAnimation)
        {
            ToastSurface.BeginAnimation(OpacityProperty, new DoubleAnimation(0.0, 1.0, TimeSpan.FromMilliseconds(120)));
            return;
        }

        ToastSurface.BeginAnimation(OpacityProperty, new DoubleAnimation(0.0, 1.0, TimeSpan.FromMilliseconds(180)) { EasingFunction = ease });
        ToastSlide.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(8.0, 0.0, TimeSpan.FromMilliseconds(200)) { EasingFunction = ease });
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
            BadgeIcon.Kind = "media-video";
            BadgeIcon.Foreground = BrushToken("RecordTextBrush");
            IconBadge.Background = BrushToken("RecordSubtleBgBrush");
            IconBadge.BorderBrush = BrushToken("RecordSubtleBorderBrush");
        }
        else if (title.Contains("Скриншот", StringComparison.OrdinalIgnoreCase))
        {
            BadgeIcon.Kind = "camera";
            BadgeIcon.Foreground = BrushToken("TextPrimaryBrush");
            IconBadge.Background = BrushToken("ControlBgBrush");
            IconBadge.BorderBrush = BrushToken("PanelBorderBrush");
        }
        else if (title.Contains("Ошибка", StringComparison.OrdinalIgnoreCase) ||
                 title.Contains("Предупреждение", StringComparison.OrdinalIgnoreCase) ||
                 title.Contains("прервана", StringComparison.OrdinalIgnoreCase))
        {
            BadgeIcon.Kind = "warning-circle";
            BadgeIcon.Foreground = BrushToken("PauseTextBrush");
            IconBadge.Background = BrushToken("PauseSubtleBgBrush");
            IconBadge.BorderBrush = BrushToken("PauseSubtleBorderBrush");
        }
        else
        {
            BadgeIcon.Kind = "check";
            BadgeIcon.Foreground = BrushToken("SuccessTextBrush");
            IconBadge.Background = BrushToken("SuccessSubtleBgBrush");
            IconBadge.BorderBrush = BrushToken("SuccessSubtleBorderBrush");
        }
    }

    private Brush BrushToken(string key) => (Brush)FindResource(key);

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
            CopyBtnIcon.Foreground = BrushToken("SuccessTextBrush");
            CopyBtnLabel.Text = "Скопировано";
        }
        catch { }
    }

    private void CloseButton_Click(object sender, RoutedEventArgs e) => Close();
}
