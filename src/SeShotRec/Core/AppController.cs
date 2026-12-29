using System.Diagnostics;
using System.Windows;
using System.Windows.Threading;
using SeShotRec.Capture;
using SeShotRec.Core.Models;
using SeShotRec.Core.Services;
using SeShotRec.Platform;
using SeShotRec.Recording;
using SeShotRec.UI.Notifications;
using SeShotRec.UI.Overlay;
using SeShotRec.UI.Recording;
using SeShotRec.UI.Settings;
using SeShotRec.UI.Tray;
using SeShotRec.UI.Updates;

namespace SeShotRec.Core;

public sealed class AppController : IDisposable
{
    private readonly SettingsService _settingsService;
    private readonly DisplayService _displayService;
    private readonly ScreenCaptureService _screenCaptureService;
    private readonly HotkeyManager _hotkeyManager;
    private readonly FfmpegProcessManager _ffmpegManager;
    private readonly IVideoRecorder _videoRecorder;
    private readonly TrayIconManager _trayIcon;
    private readonly UpdateService _updateService;
    private readonly DispatcherTimer _updateCheckTimer;

    private AppState _state = AppState.Idle;
    private RecordingFrameWindow? _recordingFrame;
    private RecordingControlBar? _recordingBar;
    private SettingsWindow? _settingsWindow;
    private UpdateAvailableWindow? _updateWindow;
    private ResultToastWindow? _activeToast;
    private bool _disposed;

    public AppController()
    {
        _settingsService = new SettingsService();
        _displayService = new DisplayService();
        _screenCaptureService = new ScreenCaptureService(_displayService);
        _hotkeyManager = new HotkeyManager();
        _ffmpegManager = new FfmpegProcessManager();
        _videoRecorder = new FfmpegVideoRecorder(_ffmpegManager);
        _trayIcon = new TrayIconManager(_displayService);
        _updateService = new UpdateService();
        _updateCheckTimer = new DispatcherTimer { Interval = TimeSpan.FromHours(12) };
        _updateCheckTimer.Tick += (_, _) => _ = CheckForUpdatesInBackgroundAsync();
        _updateCheckTimer.Start();

        _hotkeyManager.HotkeyPressed += OnHotkeyPressed;
        _videoRecorder.ErrorOccurred += OnRecorderError;
        _videoRecorder.UnexpectedStop += OnRecorderUnexpectedStop;

        _trayIcon.CaptureRequested += () => BeginRegionCapture();
        _trayIcon.RecordFullscreenRequested += () => _ = StartFullscreenRecordingAsync();
        _trayIcon.OpenScreenshotsFolderRequested += () => OpenFolder(_settingsService.Current.ScreenshotsFolder);
        _trayIcon.OpenVideosFolderRequested += () => OpenFolder(_settingsService.Current.VideosFolder);
        _trayIcon.SettingsRequested += OpenSettings;
        _trayIcon.ExitRequested += () => _ = ExitAsync();

        RegisterIdleHotkeys(showWarningIfPrintScreenTaken: true);

        // Background housekeeping: remove orphaned temp folders, pre-warm FFmpeg encoder probe, check updates
        _ = Task.Run(async () =>
        {
            FfmpegVideoRecorder.CleanupOrphanedTempDirectories();
            string? ffmpeg = _ffmpegManager.ResolveFfmpegPath(_settingsService.Current.FfmpegPath);
            if (!string.IsNullOrEmpty(ffmpeg) && _settingsService.Current.EncoderPreference == EncoderPreference.Auto)
            {
                await _ffmpegManager.SelectBestVideoEncoderAsync(ffmpeg, EncoderPreference.Auto);
            }

            await Task.Delay(4000);
            if (!_disposed)
            {
                await CheckForUpdatesInBackgroundAsync();
            }
        });
    }

    private async Task CheckForUpdatesInBackgroundAsync()
    {
        try
        {
            UpdateCheckResult result = await _updateService.CheckForUpdateAsync();
            if (_disposed || result.Status != UpdateCheckStatus.UpdateAvailable || result.Update is null)
                return;

            ReleaseUpdateInfo release = result.Update;
            if (_settingsService.IsUpdatePostponed(release.TagName))
                return;

            await Application.Current.Dispatcher.InvokeAsync(() =>
            {
                if (_disposed || _state != AppState.Idle || _updateWindow is not null || _settingsWindow is not null)
                    return;

                var win = new UpdateAvailableWindow(_updateService, release);
                _updateWindow = win;
                win.Closed += (_, _) =>
                {
                    if (ReferenceEquals(_updateWindow, win))
                        _updateWindow = null;

                    if (win.Action == UpdateDialogAction.Postpone)
                    {
                        _settingsService.PostponeUpdate(release.TagName, TimeSpan.FromDays(3));
                    }
                    else if (win.Action == UpdateDialogAction.InstallerLaunched)
                    {
                        Dispose();
                        Application.Current.Shutdown();
                    }
                };
                win.Show();
                win.Activate();
            });
        }
        catch
        {
            // Background update checks never surface errors to the user
        }
    }

    private void RegisterIdleHotkeys(bool showWarningIfPrintScreenTaken)
    {
        var s = _settingsService.Current;
        bool prtscOk = _hotkeyManager.Register(HotkeyAction.CaptureRegion, s.CaptureHotkey);
        bool fallbackOk = _hotkeyManager.Register(HotkeyAction.CaptureRegionFallback, s.CaptureFallbackHotkey);
        _hotkeyManager.Register(HotkeyAction.RecordFullscreen, s.RecordFullscreenHotkey);

        if (showWarningIfPrintScreenTaken && s.ShowNotifications && !prtscOk && !string.IsNullOrWhiteSpace(s.CaptureHotkey))
        {
            string hint = fallbackOk
                ? $"Клавиша {s.CaptureHotkey} занята Windows (Ножницы). Используйте {s.CaptureFallbackHotkey} или иконку в трее."
                : $"Клавиша {s.CaptureHotkey} занята системой. Назначьте другой хоткей в Настройках.";
            _trayIcon.ShowBalloon("SeShotRec запущен", hint);
        }
    }

    private void RegisterRecordingHotkeys()
    {
        var s = _settingsService.Current;
        _hotkeyManager.Register(HotkeyAction.PauseRecording, s.PauseRecordingHotkey);
        _hotkeyManager.Register(HotkeyAction.StopRecording, s.StopRecordingHotkey);
    }

    private void UnregisterRecordingHotkeys()
    {
        _hotkeyManager.Unregister(HotkeyAction.PauseRecording);
        _hotkeyManager.Unregister(HotkeyAction.StopRecording);
    }

    private void OnHotkeyPressed(HotkeyAction action)
    {
        switch (action)
        {
            case HotkeyAction.CaptureRegion:
            case HotkeyAction.CaptureRegionFallback:
                BeginRegionCapture();
                break;

            case HotkeyAction.RecordFullscreen:
                if (_state == AppState.Idle)
                {
                    _ = StartFullscreenRecordingAsync();
                }
                else if (_state is AppState.Recording or AppState.Paused)
                {
                    _ = StopRecordingAsync();
                }
                break;

            case HotkeyAction.PauseRecording:
                if (_state is AppState.Recording or AppState.Paused)
                {
                    _ = TogglePauseRecordingAsync();
                }
                break;

            case HotkeyAction.StopRecording:
                if (_state is AppState.Recording or AppState.Paused)
                {
                    _ = StopRecordingAsync();
                }
                break;
        }
    }

    public void BeginRegionCapture()
    {
        if (_state != AppState.Idle)
        {
            if (_state is AppState.Recording or AppState.Paused)
            {
                _recordingBar?.Activate();
            }
            return;
        }

        _state = AppState.Selecting;
        CapturedScreen? captured = null;
        OverlayResult result;

        try
        {
            captured = _screenCaptureService.CaptureVirtualScreen();
            var overlay = new SelectionOverlayWindow(
                captured,
                _displayService,
                _settingsService.Current,
                ext => _settingsService.BuildScreenshotPath(ext),
                (sysAudio, micAudio) => _settingsService.UpdateAudioPreferences(sysAudio, micAudio));

            overlay.ShowDialog();
            result = overlay.Result;
        }
        catch (Exception ex)
        {
            _state = AppState.Idle;
            ShowToast("Ошибка захвата экрана", ex.Message, isError: true);
            return;
        }
        finally
        {
            captured?.Dispose();
        }

        switch (result.Outcome)
        {
            case OverlayOutcome.CopiedToClipboard:
                _state = AppState.Idle;
                ShowToast("Скриншот скопирован", $"Область {result.RegionPx} в буфере обмена");
                break;

            case OverlayOutcome.SavedToFile:
                _state = AppState.Idle;
                ShowToast(
                    "Скриншот сохранён",
                    Path.GetFileName(result.SavedFilePath ?? string.Empty),
                    result.SavedFilePath);
                break;

            case OverlayOutcome.StartVideoRecording:
                _settingsService.UpdateAudioPreferences(result.RecordSystemAudio, result.RecordMicrophone);
                _state = AppState.StartingRecording;

                _ = StartVideoRecordingAfterOverlayAsync(
                    result.RegionPx,
                    result.RecordSystemAudio,
                    result.RecordMicrophone);
                break;

            default:
                _state = AppState.Idle;
                break;
        }
    }

    private async Task StartVideoRecordingAfterOverlayAsync(CaptureRegion regionPx, bool recSystemAudio, bool recMic)
    {
        // Give Windows a brief moment to repaint the desktop after the frozen overlay closes
        await Task.Delay(50);
        await StartVideoRecordingAsync(regionPx, recSystemAudio, recMic);
    }

    public async Task StartFullscreenRecordingAsync()
    {
        if (_state != AppState.Idle) return;

        _state = AppState.StartingRecording;
        CaptureRegion monitorBounds = _displayService.GetCurrentMonitorBounds();
        var s = _settingsService.Current;
        await StartVideoRecordingAsync(monitorBounds, s.RecordSystemAudio, s.RecordMicrophone);
    }

    private async Task StartVideoRecordingAsync(CaptureRegion requestedRegionPx, bool recSystemAudio, bool recMic)
    {
        CaptureRegion virtualBounds = _displayService.GetVirtualScreenBounds();
        CaptureRegion videoRegion = requestedRegionPx.ToEvenVideoRegion(virtualBounds);

        var s = _settingsService.Current;
        string outputPath = _settingsService.BuildVideoPath();

        var options = new RecordingOptions
        {
            Region = videoRegion,
            OutputPath = outputPath,
            Fps = s.VideoFps,
            Quality = s.VideoQuality,
            Encoder = s.EncoderPreference,
            ShowCursor = s.ShowCursorInVideo,
            RecordSystemAudio = recSystemAudio,
            RecordMicrophone = recMic,
            MicrophoneDeviceId = s.MicrophoneDeviceId
        };

        try
        {
            // Start recorder BEFORE showing active recording bar so Stop/Pause can never fire before FFmpeg starts
            await _videoRecorder.StartAsync(options, s.FfmpegPath);

            _recordingFrame = new RecordingFrameWindow(videoRegion);
            _recordingFrame.Show();

            _recordingBar = new RecordingControlBar(
                videoRegion,
                virtualBounds,
                recSystemAudio,
                recMic,
                () => _videoRecorder.Elapsed);
            _recordingBar.PauseResumeRequested += () => _ = TogglePauseRecordingAsync();
            _recordingBar.StopRequested += () => _ = StopRecordingAsync();
            _recordingBar.CancelRequested += () => _ = CancelRecordingAsync();
            _recordingBar.Show();

            _state = AppState.Recording;
            _trayIcon.SetState(isRecording: true, isPaused: false);
            RegisterRecordingHotkeys();
        }
        catch (Exception ex)
        {
            CloseRecordingUi();
            UnregisterRecordingHotkeys();
            _trayIcon.SetState(isRecording: false, isPaused: false);
            _state = AppState.Idle;

            MessageBox.Show(
                ex.Message,
                "SeShotRec — Не удалось начать запись",
                MessageBoxButton.OK,
                MessageBoxImage.Warning);
        }
    }

    private async Task TogglePauseRecordingAsync()
    {
        try
        {
            if (_state == AppState.Recording)
            {
                await _videoRecorder.PauseAsync();
                _state = AppState.Paused;
                _recordingFrame?.SetPaused(true);
                _recordingBar?.SetPaused(true);
                _trayIcon.SetState(isRecording: true, isPaused: true);
            }
            else if (_state == AppState.Paused)
            {
                await _videoRecorder.ResumeAsync();
                _state = AppState.Recording;
                _recordingFrame?.SetPaused(false);
                _recordingBar?.SetPaused(false);
                _trayIcon.SetState(isRecording: true, isPaused: false);
            }
        }
        catch (Exception ex)
        {
            ShowToast("Ошибка паузы/возобновления", ex.Message, isError: true);
        }
    }

    private async Task StopRecordingAsync()
    {
        if (_state is not (AppState.Recording or AppState.Paused)) return;

        _state = AppState.Finalizing;
        UnregisterRecordingHotkeys();
        _recordingBar?.SetFinalizing();
        _recordingFrame?.Close();
        _recordingFrame = null;

        try
        {
            string savedPath = await _videoRecorder.StopAsync();
            CloseRecordingUi();
            _trayIcon.SetState(isRecording: false, isPaused: false);
            _state = AppState.Idle;

            ShowToast("Видео сохранено", Path.GetFileName(savedPath), savedPath);
        }
        catch (Exception ex)
        {
            CloseRecordingUi();
            _trayIcon.SetState(isRecording: false, isPaused: false);
            _state = AppState.Idle;

            MessageBox.Show(
                $"Ошибка при сохранении видео:\n{ex.Message}",
                "SeShotRec",
                MessageBoxButton.OK,
                MessageBoxImage.Error);
        }
    }

    private async Task CancelRecordingAsync()
    {
        if (_state is not (AppState.Recording or AppState.Paused)) return;

        _state = AppState.Finalizing;
        UnregisterRecordingHotkeys();
        CloseRecordingUi();

        try
        {
            await _videoRecorder.CancelAsync();
        }
        finally
        {
            _trayIcon.SetState(isRecording: false, isPaused: false);
            _state = AppState.Idle;
            ShowToast("Запись отменена", "Временные файлы удалены");
        }
    }

    private void OnRecorderUnexpectedStop(string message)
    {
        Application.Current.Dispatcher.InvokeAsync(async () =>
        {
            if (_state is not (AppState.Recording or AppState.Paused)) return;

            _state = AppState.Finalizing;
            UnregisterRecordingHotkeys();
            CloseRecordingUi();

            try { await _videoRecorder.CancelAsync(); } catch { }

            _trayIcon.SetState(isRecording: false, isPaused: false);
            _state = AppState.Idle;
            ShowToast("Запись прервана", message, isError: true);
        });
    }

    private void CloseRecordingUi()
    {
        try { _recordingFrame?.Close(); } catch { }
        _recordingFrame = null;

        try { _recordingBar?.Close(); } catch { }
        _recordingBar = null;
    }

    private void OnRecorderError(string message)
    {
        Application.Current.Dispatcher.InvokeAsync(() =>
        {
            ShowToast("Предупреждение записи", message, isError: true);
        });
    }

    private void OpenFolder(string folderPath)
    {
        _settingsService.EnsureSaveFoldersExist();
        try
        {
            var psi = new ProcessStartInfo("explorer.exe") { UseShellExecute = false };
            psi.ArgumentList.Add(folderPath);
            Process.Start(psi);
        }
        catch { }
    }

    private void OpenSettings()
    {
        if (_settingsWindow is not null)
        {
            _settingsWindow.Activate();
            return;
        }

        _settingsService.SyncAutostartFromRegistry();
        string previousFfmpegPath = _settingsService.Current.FfmpegPath;
        var win = new SettingsWindow(_settingsService.Current, _ffmpegManager, _updateService, _settingsService);
        _settingsWindow = win;
        win.Closed += (_, _) =>
        {
            if (ReferenceEquals(_settingsWindow, win))
                _settingsWindow = null;
        };

        bool? dialogResult = win.ShowDialog();
        if (win.UpdateInstallerLaunched)
        {
            Dispose();
            Application.Current.Shutdown();
            return;
        }
        if (win.UninstallRequested)
        {
            _ = UninstallAndExitAsync(win.RemoveSettingsOnUninstall);
            return;
        }

        if (dialogResult == true && win.SavedSettings is not null)
        {
            _settingsService.Save(win.SavedSettings);
            if (!string.Equals(previousFfmpegPath, win.SavedSettings.FfmpegPath, StringComparison.OrdinalIgnoreCase))
            {
                _ffmpegManager.InvalidateEncoderCache();
            }
            RegisterIdleHotkeys(showWarningIfPrintScreenTaken: false);

            if (win.SavedSettings.RunAsAdministrator && !ElevationHelper.IsRunningAsAdministrator())
            {
                if (ElevationHelper.TryRestartAsAdministrator())
                {
                    Dispose();
                    Application.Current.Shutdown();
                    return;
                }
            }

            ShowToast("Настройки сохранены", "Изменения применены");
        }
    }

    private void ShowToast(string title, string subtitle, string? filePath = null, bool isError = false)
    {
        if (!isError && !_settingsService.Current.ShowNotifications)
            return;

        try { _activeToast?.Close(); } catch { }
        _activeToast = new ResultToastWindow(title, subtitle, _displayService, filePath);
        _activeToast.Closed += (_, _) => _activeToast = null;
        _activeToast.Show();
    }

    private async Task UninstallAndExitAsync(bool removeUserSettings)
    {
        if (_state is AppState.Recording or AppState.Paused)
        {
            await CancelRecordingAsync();
        }

        Dispose();
        UninstallerService.PerformUninstall(removeUserSettings);
        Application.Current.Shutdown();
    }

    private async Task ExitAsync()
    {
        if (_state is AppState.Recording or AppState.Paused)
        {
            await StopRecordingAsync();
        }
        Dispose();
        Application.Current.Shutdown();
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        _updateCheckTimer.Stop();
        try { _updateWindow?.Close(); } catch { }
        _updateWindow = null;
        CloseRecordingUi();
        _hotkeyManager.Dispose();
        _trayIcon.Dispose();
        _videoRecorder.Dispose();
        _updateService.Dispose();
    }
}
