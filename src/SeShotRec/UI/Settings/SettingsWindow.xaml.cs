using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using Microsoft.Win32;
using SeShotRec.Core.Models;
using SeShotRec.Platform;
using SeShotRec.Recording;

namespace SeShotRec.UI.Settings;

public partial class SettingsWindow : Window
{
    private static readonly SolidColorBrush OkFg = Freeze(Color.FromRgb(0x7D, 0xD3, 0xB0));
    private static readonly SolidColorBrush OkBg = Freeze(Color.FromArgb(0x24, 0x4B, 0xA8, 0x86));
    private static readonly SolidColorBrush ErrFg = Freeze(Color.FromRgb(0xEA, 0x7A, 0x86));
    private static readonly SolidColorBrush ErrBg = Freeze(Color.FromArgb(0x24, 0xD9, 0x4E, 0x5D));

    private readonly AppSettings _workingCopy;
    private readonly FfmpegProcessManager _ffmpegManager;

    public AppSettings? SavedSettings { get; private set; }
    public bool UninstallRequested { get; private set; }
    public bool RemoveSettingsOnUninstall { get; private set; }

    public SettingsWindow(AppSettings current, FfmpegProcessManager ffmpegManager)
    {
        InitializeComponent();
        _workingCopy = current.Clone();
        _ffmpegManager = ffmpegManager;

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

            // Colorref BGR for #1C1E22 -> 0x00221E1C
            int captionColor = 0x00221E1C;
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
            FfmpegStatusIcon.Foreground = OkFg;
            FfmpegStatusText.Text = $"FFmpeg готов: {resolved}";
            FfmpegStatusText.Foreground = OkFg;
            FfmpegStatusPill.Background = OkBg;
        }
        else
        {
            FfmpegStatusIcon.Kind = "alert-circle";
            FfmpegStatusIcon.Foreground = ErrFg;
            FfmpegStatusText.Text = "FFmpeg не найден (установите: winget install Gyan.FFmpeg.Essentials)";
            FfmpegStatusText.Foreground = ErrFg;
            FfmpegStatusPill.Background = ErrBg;
        }
    }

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

    private static SolidColorBrush Freeze(Color c)
    {
        var b = new SolidColorBrush(c);
        b.Freeze();
        return b;
    }
}
