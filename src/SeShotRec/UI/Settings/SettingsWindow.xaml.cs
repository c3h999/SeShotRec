using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using Microsoft.Win32;
using SeShotRec.Core.Models;
using SeShotRec.Core.Services;
using SeShotRec.Platform;
using SeShotRec.Recording;
using SeShotRec.UI.Updates;

namespace SeShotRec.UI.Settings;

public partial class SettingsWindow : Window
{
    private readonly AppSettings _workingCopy;
    private readonly FfmpegProcessManager _ffmpegManager;
    private readonly UpdateService _updateService;
    private readonly SettingsService _settingsService;

    public AppSettings? SavedSettings { get; private set; }
    public bool UninstallRequested { get; private set; }
    public bool RemoveSettingsOnUninstall { get; private set; }
    public bool UpdateInstallerLaunched { get; private set; }

    public SettingsWindow(
        AppSettings current,
        FfmpegProcessManager ffmpegManager,
        UpdateService updateService,
        SettingsService settingsService)
    {
        InitializeComponent();
        _workingCopy = current.Clone();
        _ffmpegManager = ffmpegManager;
        _updateService = updateService;
        _settingsService = settingsService;

        VersionBadgeText.Text = UpdateService.CurrentVersionDisplay;
        UpdateStatusText.Text = $"Текущая версия: {UpdateService.CurrentVersionDisplay}";

        SourceInitialized += (_, _) => ApplyDarkTitleBar();
        PopulateFields();
    }

    private void ApplyDarkTitleBar()
    {
        try
        {
            IntPtr hwnd = new WindowInteropHelper(this).Handle;
            if (hwnd == IntPtr.Zero) return;

            int useDark = 1;
            Win32Native.DwmSetWindowAttribute(hwnd, Win32Native.DWMWA_USE_IMMERSIVE_DARK_MODE, ref useDark, Marshal.SizeOf<int>());

            // Colorref BGR for #191B1F -> 0x001F1B19
            int captionColor = 0x001F1B19;
            Win32Native.DwmSetWindowAttribute(hwnd, Win32Native.DWMWA_CAPTION_COLOR, ref captionColor, Marshal.SizeOf<int>());
        }
        catch { }
    }

    private void PopulateFields()
    {
        ScreenshotsFolderBox.Text = _workingCopy.ScreenshotsFolder;
        VideosFolderBox.Text = _workingCopy.VideosFolder;
        SelectComboByTag(ImageFormatCombo, _workingCopy.ImageFormat);
        QuickSaveCheck.IsChecked = _workingCopy.QuickSaveOnCtrlS;

        SelectComboByTag(FpsCombo, _workingCopy.VideoFps.ToString());
        SelectComboByTag(QualityCombo, _workingCopy.VideoQuality.ToString());
        SelectComboByTag(EncoderCombo, _workingCopy.EncoderPreference.ToString());
        ShowCursorCheck.IsChecked = _workingCopy.ShowCursorInVideo;

        FfmpegPathBox.Text = _workingCopy.FfmpegPath;
        _ = RefreshFfmpegStatusAsync();

        SystemAudioCheck.IsChecked = _workingCopy.RecordSystemAudio;
        MicAudioCheck.IsChecked = _workingCopy.RecordMicrophone;

        var mics = AudioDeviceService.GetMicrophones();
        MicrophoneCombo.ItemsSource = mics;
        MicrophoneCombo.SelectedValue = mics.Any(m => m.Id == _workingCopy.MicrophoneDeviceId)
            ? _workingCopy.MicrophoneDeviceId
            : string.Empty;

        CaptureHotkeyBox.Text = _workingCopy.CaptureHotkey;
        FallbackHotkeyBox.Text = _workingCopy.CaptureFallbackHotkey;
        FullscreenHotkeyBox.Text = _workingCopy.RecordFullscreenHotkey;
        PauseHotkeyBox.Text = _workingCopy.PauseRecordingHotkey;
        StopHotkeyBox.Text = _workingCopy.StopRecordingHotkey;

        ShowNotificationsCheck.IsChecked = _workingCopy.ShowNotifications;
        AutostartCheck.IsChecked = _workingCopy.AutostartWithWindows;
        RunAsAdminCheck.IsChecked = _workingCopy.RunAsAdministrator;
        AdminActiveBadge.Visibility = ElevationHelper.IsRunningAsAdministrator()
            ? Visibility.Visible
            : Visibility.Collapsed;
    }

    private async Task RefreshFfmpegStatusAsync()
    {
        string configured = FfmpegPathBox.Text.Trim();
        string? resolved = await _ffmpegManager.ResolveFfmpegPathAsync(configured);

        if (!IsLoaded && !IsVisible) return;

        if (!string.IsNullOrEmpty(resolved))
        {
            FfmpegStatusIcon.Kind = "check";
            FfmpegStatusIcon.Foreground = BrushToken("SuccessTextBrush");
            FfmpegStatusText.Text = $"FFmpeg готов: {resolved}";
            FfmpegStatusText.Foreground = BrushToken("SuccessTextBrush");
            FfmpegStatusPill.Background = BrushToken("SuccessSubtleBgBrush");
            FfmpegStatusPill.BorderBrush = BrushToken("SuccessSubtleBorderBrush");
        }
        else
        {
            FfmpegStatusIcon.Kind = "warning-circle";
            FfmpegStatusIcon.Foreground = BrushToken("RecordTextBrush");
            FfmpegStatusText.Text = "FFmpeg не найден (установите: winget install Gyan.FFmpeg.Essentials)";
            FfmpegStatusText.Foreground = BrushToken("RecordTextBrush");
            FfmpegStatusPill.Background = BrushToken("RecordSubtleBgBrush");
            FfmpegStatusPill.BorderBrush = BrushToken("RecordSubtleBorderBrush");
        }
    }

    private Brush BrushToken(string key) => (Brush)FindResource(key);

    private static void SelectComboByTag(ComboBox combo, string tag)
    {
        foreach (ComboBoxItem item in combo.Items)
        {
            if (string.Equals(item.Tag?.ToString(), tag, StringComparison.OrdinalIgnoreCase))
            {
                combo.SelectedItem = item;
                return;
            }
        }
        if (combo.Items.Count > 0) combo.SelectedIndex = 0;
    }

    private static string GetSelectedTag(ComboBox combo, string fallback) =>
        (combo.SelectedItem as ComboBoxItem)?.Tag?.ToString() ?? fallback;

    private void BrowseFolder(TextBox targetBox, string title, Environment.SpecialFolder fallbackFolder)
    {
        var dlg = new OpenFolderDialog
        {
            Title = title,
            InitialDirectory = Directory.Exists(targetBox.Text)
                ? targetBox.Text
                : Environment.GetFolderPath(fallbackFolder)
        };
        if (dlg.ShowDialog(this) == true)
        {
            targetBox.Text = dlg.FolderName;
        }
    }

    private void BrowseScreenshotsFolder_Click(object sender, RoutedEventArgs e) =>
        BrowseFolder(ScreenshotsFolderBox, "Выберите папку для сохранения скриншотов", Environment.SpecialFolder.MyPictures);

    private void BrowseVideosFolder_Click(object sender, RoutedEventArgs e) =>
        BrowseFolder(VideosFolderBox, "Выберите папку для сохранения видео", Environment.SpecialFolder.MyVideos);

    private void BrowseFfmpeg_Click(object sender, RoutedEventArgs e)
    {
        var dlg = new OpenFileDialog
        {
            Title = "Укажите ffmpeg.exe",
            Filter = "FFmpeg (ffmpeg.exe)|ffmpeg.exe|Исполняемые файлы (*.exe)|*.exe"
        };
        if (dlg.ShowDialog(this) == true)
        {
            FfmpegPathBox.Text = dlg.FileName;
            _ = RefreshFfmpegStatusAsync();
        }
    }

    private void HotkeyBox_PreviewKeyDown(object sender, KeyEventArgs e)
    {
        e.Handled = true;
        if (sender is not TextBox box) return;

        Key key = e.Key == Key.System ? e.SystemKey : e.Key;
        if (key == Key.Back || key == Key.Delete)
        {
            box.Text = string.Empty;
            return;
        }

        string formatted = HotkeyManager.FormatHotkey(Keyboard.Modifiers, key);
        if (!string.IsNullOrEmpty(formatted))
        {
            box.Text = formatted;
        }
    }

    private void Save_Click(object sender, RoutedEventArgs e)
    {
        _workingCopy.ScreenshotsFolder = ScreenshotsFolderBox.Text.Trim();
        _workingCopy.VideosFolder = VideosFolderBox.Text.Trim();
        _workingCopy.ImageFormat = GetSelectedTag(ImageFormatCombo, "png");
        _workingCopy.QuickSaveOnCtrlS = QuickSaveCheck.IsChecked == true;

        _workingCopy.VideoFps = int.TryParse(GetSelectedTag(FpsCombo, "30"), out int fps) ? fps : 30;
        _workingCopy.VideoQuality = Enum.TryParse<VideoQualityPreset>(GetSelectedTag(QualityCombo, "High"), out var q)
            ? q : VideoQualityPreset.High;
        _workingCopy.EncoderPreference = Enum.TryParse<EncoderPreference>(GetSelectedTag(EncoderCombo, "Auto"), out var enc)
            ? enc : EncoderPreference.Auto;
        _workingCopy.ShowCursorInVideo = ShowCursorCheck.IsChecked == true;
        _workingCopy.FfmpegPath = FfmpegPathBox.Text.Trim();

        _workingCopy.RecordSystemAudio = SystemAudioCheck.IsChecked == true;
        _workingCopy.RecordMicrophone = MicAudioCheck.IsChecked == true;
        _workingCopy.MicrophoneDeviceId = MicrophoneCombo.SelectedValue?.ToString() ?? string.Empty;

        _workingCopy.CaptureHotkey = CaptureHotkeyBox.Text.Trim();
        _workingCopy.CaptureFallbackHotkey = FallbackHotkeyBox.Text.Trim();
        _workingCopy.RecordFullscreenHotkey = FullscreenHotkeyBox.Text.Trim();
        _workingCopy.PauseRecordingHotkey = PauseHotkeyBox.Text.Trim();
        _workingCopy.StopRecordingHotkey = StopHotkeyBox.Text.Trim();

        _workingCopy.ShowNotifications = ShowNotificationsCheck.IsChecked == true;
        _workingCopy.AutostartWithWindows = AutostartCheck.IsChecked == true;
        _workingCopy.RunAsAdministrator = RunAsAdminCheck.IsChecked == true;

        SavedSettings = _workingCopy;
        DialogResult = true;
        Close();
    }

    private async void CheckUpdates_Click(object sender, RoutedEventArgs e)
    {
        CheckUpdatesBtn.IsEnabled = false;
        CheckUpdatesLabel.Text = "Проверка…";
        UpdateStatusText.Text = "Подключение к GitHub…";
        UpdateStatusText.Foreground = BrushToken("TextMutedBrush");

        try
        {
            UpdateCheckResult result = await _updateService.CheckForUpdateAsync();
            if (!IsLoaded && !IsVisible) return;

            switch (result.Status)
            {
                case UpdateCheckStatus.UpdateAvailable when result.Update is not null:
                    UpdateStatusText.Text = $"Доступна версия {result.Update.TagName}";
                    UpdateStatusText.Foreground = BrushToken("SuccessTextBrush");

                    var dlg = new UpdateAvailableWindow(_updateService, result.Update) { Owner = this };
                    dlg.ShowDialog();

                    if (dlg.Action == UpdateDialogAction.InstallerLaunched)
                    {
                        UpdateInstallerLaunched = true;
                        DialogResult = false;
                        Close();
                        return;
                    }
                    if (dlg.Action == UpdateDialogAction.Postpone)
                    {
                        _settingsService.PostponeUpdate(result.Update.TagName, TimeSpan.FromDays(3));
                        UpdateStatusText.Text = $"Обновление {result.Update.TagName} отложено";
                        UpdateStatusText.Foreground = BrushToken("TextMutedBrush");
                    }
                    break;

                case UpdateCheckStatus.UpToDate:
                    UpdateStatusText.Text = $"Установлена актуальная версия ({UpdateService.CurrentVersionDisplay})";
                    UpdateStatusText.Foreground = BrushToken("SuccessTextBrush");
                    break;

                default:
                    UpdateStatusText.Text = result.ErrorMessage ?? "Не удалось проверить обновления";
                    UpdateStatusText.Foreground = BrushToken("RecordTextBrush");
                    break;
            }
        }
        finally
        {
            if (IsLoaded || IsVisible)
            {
                CheckUpdatesBtn.IsEnabled = true;
                CheckUpdatesLabel.Text = "Проверить обновления";
            }
        }
    }

    private void Uninstall_Click(object sender, RoutedEventArgs e)
    {
        var confirm = new ConfirmUninstallWindow { Owner = this };
        if (confirm.ShowDialog() == true)
        {
            UninstallRequested = true;
            RemoveSettingsOnUninstall = confirm.RemoveUserSettings;
            DialogResult = false;
            Close();
        }
    }

    private void Cancel_Click(object sender, RoutedEventArgs e)
    {
        DialogResult = false;
        Close();
    }
}
