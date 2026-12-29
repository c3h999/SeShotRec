using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using SeShotRec.Core.Services;
using SeShotRec.Platform;

namespace SeShotRec.UI.Updates;

public enum UpdateDialogAction
{
    Dismissed,
    Postpone,
    InstallerLaunched
}

public partial class UpdateAvailableWindow : Window
{
    private readonly UpdateService _updateService;
    private readonly ReleaseUpdateInfo _release;
    private CancellationTokenSource? _downloadCts;
    private bool _isDownloading;

    public UpdateDialogAction Action { get; private set; } = UpdateDialogAction.Dismissed;

    public UpdateAvailableWindow(UpdateService updateService, ReleaseUpdateInfo release)
    {
        InitializeComponent();
        _updateService = updateService;
        _release = release;

        CurrentVersionText.Text = UpdateService.CurrentVersionDisplay;
        NewVersionText.Text = release.TagName;
        ReleaseNotesText.Text = FormatReleaseNotes(release.ReleaseNotes);

        SourceInitialized += (_, _) => ApplyDarkTitleBar();
        Closed += (_, _) =>
        {
            _downloadCts?.Cancel();
            _downloadCts?.Dispose();
            _downloadCts = null;
        };
    }

    private void ApplyDarkTitleBar()
    {
        try
        {
            IntPtr hwnd = new WindowInteropHelper(this).Handle;
            if (hwnd == IntPtr.Zero) return;

            int useDark = 1;
            Win32Native.DwmSetWindowAttribute(hwnd, Win32Native.DWMWA_USE_IMMERSIVE_DARK_MODE, ref useDark, Marshal.SizeOf<int>());

            int captionColor = 0x001F1B19; // #191B1F BGR
            Win32Native.DwmSetWindowAttribute(hwnd, Win32Native.DWMWA_CAPTION_COLOR, ref captionColor, Marshal.SizeOf<int>());
        }
        catch { }
    }

    private static string FormatReleaseNotes(string raw)
    {
        if (string.IsNullOrWhiteSpace(raw))
            return "Доступна новая версия с улучшениями и исправлениями.";

        // Light Markdown cleanup so release notes read cleanly as plain text
        string[] lines = raw.Replace("\r\n", "\n").Split('\n');
        var cleaned = new List<string>(lines.Length);
        foreach (string line in lines)
        {
            string trimmed = line.TrimEnd();
            if (trimmed.StartsWith("## ", StringComparison.Ordinal))
                trimmed = trimmed[3..];
            else if (trimmed.StartsWith("### ", StringComparison.Ordinal))
                trimmed = trimmed[4..];
            else if (trimmed.StartsWith("- ", StringComparison.Ordinal))
                trimmed = "• " + trimmed[2..];

            trimmed = trimmed.Replace("**", string.Empty).Replace("`", string.Empty);
            cleaned.Add(trimmed);
        }

        return string.Join(Environment.NewLine, cleaned).Trim();
    }

    private async void Update_Click(object sender, RoutedEventArgs e)
    {
        if (_isDownloading) return;

        if (string.IsNullOrWhiteSpace(_release.InstallerDownloadUrl))
        {
            UpdateService.OpenReleasePage(_release.HtmlUrl);
            Action = UpdateDialogAction.Dismissed;
            Close();
            return;
        }

        _isDownloading = true;
        UpdateBtn.IsEnabled = false;
        PostponeBtn.Content = "Отмена";
        ErrorBanner.Visibility = Visibility.Collapsed;
        DownloadPanel.Visibility = Visibility.Visible;
        DownloadStatusText.Text = "Загрузка установщика…";
        DownloadPercentText.Text = "0%";
        ProgressFill.Width = 0;

        _downloadCts = new CancellationTokenSource();

        var progress = new Progress<double>(pct =>
        {
            double clamped = Math.Clamp(pct, 0, 100);
            DownloadPercentText.Text = $"{(int)Math.Round(clamped)}%";
            double trackWidth = ProgressTrack.ActualWidth > 0 ? ProgressTrack.ActualWidth : 420;
            ProgressFill.Width = trackWidth * clamped / 100.0;
        });

        try
        {
            string installerPath = await _updateService.DownloadInstallerAsync(_release, progress, _downloadCts.Token);
            DownloadStatusText.Text = "Запуск установщика…";
            UpdateService.LaunchInstaller(installerPath);

            Action = UpdateDialogAction.InstallerLaunched;
            DialogResult = true;
            Close();
        }
        catch (OperationCanceledException)
        {
            DownloadPanel.Visibility = Visibility.Collapsed;
            UpdateBtn.IsEnabled = true;
            PostponeBtn.Content = "Отложить";
        }
        catch (Exception ex)
        {
            DownloadPanel.Visibility = Visibility.Collapsed;
            ErrorText.Text = ex.Message;
            ErrorBanner.Visibility = Visibility.Visible;
            UpdateBtn.IsEnabled = true;
            PostponeBtn.Content = "Отложить";
        }
        finally
        {
            _isDownloading = false;
            _downloadCts?.Dispose();
            _downloadCts = null;
        }
    }

    private void Postpone_Click(object sender, RoutedEventArgs e)
    {
        if (_isDownloading)
        {
            _downloadCts?.Cancel();
            return;
        }

        Action = UpdateDialogAction.Postpone;
        DialogResult = false;
        Close();
    }

    private void OpenGitHub_Click(object sender, RoutedEventArgs e)
    {
        try { UpdateService.OpenReleasePage(_release.HtmlUrl); } catch { }
    }
}
