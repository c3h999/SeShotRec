using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using Microsoft.Win32;
using SeShotRec.Setup.Services;

namespace SeShotRec.Setup.UI;

public partial class SetupWindow : Window
{
    private const int DWMWA_USE_IMMERSIVE_DARK_MODE = 20;
    private const int DWMWA_CAPTION_COLOR = 35;

    private readonly InstallService _installService = new();
    private string? _installedExePath;
    private bool _isInstalling;

    public SetupWindow()
    {
        InitializeComponent();
        InstallDirBox.Text = InstallService.DefaultInstallDirectory;
        AutostartCheck.IsChecked = InstallService.IsAutostartEnabledInRegistry();
        VersionBadgeText.Text = $"v{InstallService.CurrentVersionString}";

        SourceInitialized += (_, _) => ApplyDarkTitleBar();
        Loaded += (_, _) => _ = CheckFfmpegAsync();
    }

    private void ApplyDarkTitleBar()
    {
        try
        {
            IntPtr hwnd = new WindowInteropHelper(this).Handle;
            if (hwnd == IntPtr.Zero) return;

            int useDark = 1;
            DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, ref useDark, Marshal.SizeOf<int>());

            int captionColor = 0x001F1B19; // #191B1F BGR
            DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, ref captionColor, Marshal.SizeOf<int>());
        }
        catch { }
    }

    private async Task CheckFfmpegAsync()
    {
        FfmpegStatusText.Text = "Проверка наличия FFmpeg…";
        string? ffmpeg = await Task.Run(InstallService.FindInstalledFfmpeg);

        if (!string.IsNullOrEmpty(ffmpeg))
        {
            FfmpegStatusIcon.Kind = "check";
            FfmpegStatusIcon.Foreground = BrushToken("SuccessTextBrush");
            FfmpegStatusText.Text = "FFmpeg уже установлен в системе";
            FfmpegStatusText.Foreground = BrushToken("SuccessTextBrush");
            FfmpegStatusPill.Background = BrushToken("SuccessSubtleBgBrush");
            FfmpegStatusPill.BorderBrush = BrushToken("SuccessSubtleBorderBrush");
            InstallFfmpegCheck.Visibility = Visibility.Collapsed;
            InstallFfmpegCheck.IsChecked = false;
        }
        else
        {
            FfmpegStatusIcon.Kind = "warning-circle";
            FfmpegStatusIcon.Foreground = BrushToken("PauseTextBrush");
            FfmpegStatusText.Text = "FFmpeg не найден (нужен для записи видео)";
            FfmpegStatusText.Foreground = BrushToken("PauseTextBrush");
            FfmpegStatusPill.Background = BrushToken("PauseSubtleBgBrush");
            FfmpegStatusPill.BorderBrush = BrushToken("PauseSubtleBorderBrush");
            InstallFfmpegCheck.Visibility = Visibility.Visible;
            InstallFfmpegCheck.IsChecked = true;
        }
    }

    private Brush BrushToken(string key) => (Brush)FindResource(key);

    private void BrowseDir_Click(object sender, RoutedEventArgs e)
    {
        var dlg = new OpenFolderDialog
        {
            Title = "Выберите папку для установки SeShotRec",
            InitialDirectory = Directory.Exists(InstallDirBox.Text)
                ? InstallDirBox.Text
                : Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData)
        };

        if (dlg.ShowDialog(this) == true)
        {
            string selected = dlg.FolderName;
            if (!selected.EndsWith("SeShotRec", StringComparison.OrdinalIgnoreCase))
            {
                selected = Path.Combine(selected, "SeShotRec");
            }
            InstallDirBox.Text = selected;
        }
    }

    private async void Install_Click(object sender, RoutedEventArgs e)
    {
        if (_isInstalling) return;

        string targetDir = InstallDirBox.Text.Trim();
        if (string.IsNullOrWhiteSpace(targetDir))
        {
            MessageBox.Show(this, "Укажите папку для установки.", "SeShotRec Setup", MessageBoxButton.OK, MessageBoxImage.Warning);
            return;
        }

        _isInstalling = true;
        ConfigStepPanel.Visibility = Visibility.Collapsed;
        ProgressStepPanel.Visibility = Visibility.Visible;
        InstallBtn.IsEnabled = false;
        CancelBtn.IsEnabled = false;

        var options = new InstallOptions
        {
            InstallDirectory = targetDir,
            CreateDesktopShortcut = DesktopShortcutCheck.IsChecked == true,
            CreateStartMenuShortcut = StartMenuShortcutCheck.IsChecked == true,
            EnableAutostart = AutostartCheck.IsChecked == true,
            InstallFfmpegIfMissing = InstallFfmpegCheck.Visibility == Visibility.Visible && InstallFfmpegCheck.IsChecked == true
        };

        var progress = new Progress<(int Percent, string Status)>(update =>
        {
            ProgressStatusText.Text = update.Status;
            double trackWidth = ProgressFill.Parent is FrameworkElement fe && fe.ActualWidth > 0 ? fe.ActualWidth : 470;
            ProgressFill.Width = trackWidth * Math.Clamp(update.Percent, 0, 100) / 100.0;
        });

        try
        {
            _installedExePath = await _installService.InstallAsync(options, progress);

            ProgressStepPanel.Visibility = Visibility.Collapsed;
            DoneStepPanel.Visibility = Visibility.Visible;
            InstalledPathText.Text = targetDir;

            CancelBtn.Visibility = Visibility.Collapsed;
            InstallBtn.Visibility = Visibility.Collapsed;
            FinishBtn.Visibility = Visibility.Visible;
        }
        catch (Exception ex)
        {
            ProgressStepPanel.Visibility = Visibility.Collapsed;
            ConfigStepPanel.Visibility = Visibility.Visible;
            InstallBtn.IsEnabled = true;
            CancelBtn.IsEnabled = true;

            MessageBox.Show(
                this,
                $"Не удалось завершить установку:\n{ex.Message}",
                "SeShotRec Setup",
                MessageBoxButton.OK,
                MessageBoxImage.Error);
        }
        finally
        {
            _isInstalling = false;
        }
    }

    private void Finish_Click(object sender, RoutedEventArgs e)
    {
        if (LaunchAfterInstallCheck.IsChecked == true && !string.IsNullOrEmpty(_installedExePath) && File.Exists(_installedExePath))
        {
            try
            {
                Process.Start(new ProcessStartInfo(_installedExePath) { UseShellExecute = true });
            }
            catch { }
        }
        Close();
    }

    private void Cancel_Click(object sender, RoutedEventArgs e)
    {
        if (!_isInstalling) Close();
    }

    [DllImport("dwmapi.dll", PreserveSig = true)]
    private static extern int DwmSetWindowAttribute(IntPtr hwnd, int attr, ref int attrValue, int attrSize);
}
