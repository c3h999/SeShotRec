using System.Windows;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;
using SeShotRec.Core.Models;
using SeShotRec.Platform;

namespace SeShotRec.UI.Recording;

public partial class RecordingControlBar : Window
{
    private static readonly SolidColorBrush PauseDotBrush = Freeze(Color.FromRgb(0xD9, 0x9B, 0x38));
    private static readonly SolidColorBrush PauseBgBrush = Freeze(Color.FromArgb(0x26, 0xD9, 0x9B, 0x38));
    private static readonly SolidColorBrush PauseBorderBrush = Freeze(Color.FromArgb(0x55, 0xD9, 0x9B, 0x38));

    private static readonly SolidColorBrush RecDotBrush = Freeze(Color.FromRgb(0xD9, 0x4E, 0x5D));
    private static readonly SolidColorBrush RecBgBrush = Freeze(Color.FromArgb(0x26, 0xD9, 0x4E, 0x5D));
    private static readonly SolidColorBrush RecBorderBrush = Freeze(Color.FromArgb(0x44, 0xD9, 0x4E, 0x5D));

    private static readonly SolidColorBrush SaveDotBrush = Freeze(Color.FromRgb(0xB8, 0xBE, 0xCA));
    private static readonly SolidColorBrush SaveBgBrush = Freeze(Color.FromRgb(0x2B, 0x2E, 0x36));
    private static readonly SolidColorBrush SaveBorderBrush = Freeze(Color.FromRgb(0x4A, 0x50, 0x5E));

    private readonly CaptureRegion _regionPx;
    private readonly CaptureRegion _virtualBoundsPx;
    private readonly Func<TimeSpan> _elapsedProvider;
    private readonly DispatcherTimer _uiTimer;
    private bool _isPaused;
    private bool _blinkPhase;

    public event Action? PauseResumeRequested;
    public event Action? StopRequested;
    public event Action? CancelRequested;

    public RecordingControlBar(
        CaptureRegion regionPx,
        CaptureRegion virtualBoundsPx,
        bool recordSystemAudio,
        bool recordMicrophone,
        Func<TimeSpan> elapsedProvider)
    {
        InitializeComponent();

        _regionPx = regionPx;
        _virtualBoundsPx = virtualBoundsPx;
        _elapsedProvider = elapsedProvider;

        ResolutionText.Text = $"{regionPx.Width}×{regionPx.Height}";
        SysAudioBadge.Visibility = recordSystemAudio ? Visibility.Visible : Visibility.Collapsed;
        MicAudioBadge.Visibility = recordMicrophone ? Visibility.Visible : Visibility.Collapsed;
        MutedAudioBadge.Visibility = (!recordSystemAudio && !recordMicrophone) ? Visibility.Visible : Visibility.Collapsed;

        _uiTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(250) };
        _uiTimer.Tick += (_, _) =>
        {
            TimeSpan t = _elapsedProvider();
            TimerText.Text = t.TotalHours >= 1
                ? t.ToString(@"hh\:mm\:ss")
                : t.ToString(@"mm\:ss");

            if (!_isPaused)
            {
                _blinkPhase = !_blinkPhase;
                StatusDot.Opacity = _blinkPhase ? 1.0 : 0.35;
            }
        };

        SourceInitialized += (_, _) =>
        {
            WindowExclusionHelper.HideFromAltTab(this);
            WindowExclusionHelper.SetExcludedFromCapture(this, true);
        };

        Loaded += (_, _) =>
        {
            PositionNearRegion();
            _uiTimer.Start();
        };

        Closed += (_, _) => _uiTimer.Stop();
    }

    private void PositionNearRegion()
    {
        var dpi = VisualTreeHelper.GetDpi(this);
        int barW = (int)Math.Round(ActualWidth * dpi.DpiScaleX);
        int barH = (int)Math.Round(ActualHeight * dpi.DpiScaleY);

        int x = _regionPx.X + (_regionPx.Width - barW) / 2;
        int y = _regionPx.Bottom + 10;

        if (y + barH > _virtualBoundsPx.Bottom - 8)
        {
            int aboveY = _regionPx.Y - barH - 10;
            y = aboveY >= _virtualBoundsPx.Y + 8
                ? aboveY
                : _regionPx.Bottom - barH - 16;
        }

        x = Math.Clamp(x, _virtualBoundsPx.X + 8, Math.Max(_virtualBoundsPx.X + 8, _virtualBoundsPx.Right - barW - 8));
        y = Math.Clamp(y, _virtualBoundsPx.Y + 8, Math.Max(_virtualBoundsPx.Y + 8, _virtualBoundsPx.Bottom - barH - 8));

        WindowExclusionHelper.SetPhysicalPosition(this, x, y);
    }

    public void SetPaused(bool paused)
    {
        _isPaused = paused;
        if (paused)
        {
            StatusDot.Fill = PauseDotBrush;
            StatusDot.Opacity = 1.0;
            StatusPill.Background = PauseBgBrush;
            StatusPill.BorderBrush = PauseBorderBrush;
            PauseResumeIcon.Kind = "play";
            PauseResumeLabel.Text = "Продолжить";
        }
        else
        {
            StatusDot.Fill = RecDotBrush;
            StatusPill.Background = RecBgBrush;
            StatusPill.BorderBrush = RecBorderBrush;
            PauseResumeIcon.Kind = "pause";
            PauseResumeLabel.Text = "Пауза";
        }
    }

    public void SetFinalizing()
    {
        _uiTimer.Stop();
        PauseResumeBtn.IsEnabled = false;
        StopBtn.IsEnabled = false;
        CancelBtn.IsEnabled = false;
        StatusDot.Fill = SaveDotBrush;
        StatusDot.Opacity = 1.0;
        StatusPill.Background = SaveBgBrush;
        StatusPill.BorderBrush = SaveBorderBrush;
        TimerText.Text = "Сохранение...";
    }

    private static SolidColorBrush Freeze(Color c)
    {
        var b = new SolidColorBrush(c);
        b.Freeze();
        return b;
    }

    private void DragBar_MouseLeftButtonDown(object sender, MouseButtonEventArgs e)
    {
        if (e.ButtonState == MouseButtonState.Pressed)
        {
            try { DragMove(); } catch { }
        }
    }

    private void PauseResumeBtn_Click(object sender, RoutedEventArgs e) => PauseResumeRequested?.Invoke();
    private void StopBtn_Click(object sender, RoutedEventArgs e) => StopRequested?.Invoke();
    private void CancelBtn_Click(object sender, RoutedEventArgs e) => CancelRequested?.Invoke();
}
