namespace SeShotRec.Core.Models;

public sealed class AppSettings
{
    // Legacy property kept for smooth migration of existing settings.json
    public string? SaveFolder { get; set; }

    public string ScreenshotsFolder { get; set; } =
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyPictures), "SeShotRec");

    public string VideosFolder { get; set; } =
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyVideos), "SeShotRec");

    public string ImageFormat { get; set; } = "png"; // "png" or "jpg"
    public bool QuickSaveOnCtrlS { get; set; } = true;

    public int VideoFps { get; set; } = 30;
    public VideoQualityPreset VideoQuality { get; set; } = VideoQualityPreset.High;
    public EncoderPreference EncoderPreference { get; set; } = EncoderPreference.Auto;
    public bool ShowCursorInVideo { get; set; } = true;

    public bool RecordSystemAudio { get; set; } = true;
    public bool RecordMicrophone { get; set; } = true;
    public string MicrophoneDeviceId { get; set; } = string.Empty;

    public string CaptureHotkey { get; set; } = "PrintScreen";
    public string CaptureFallbackHotkey { get; set; } = "Ctrl+Shift+1";
    public string RecordFullscreenHotkey { get; set; } = "Ctrl+Shift+R";
    public string PauseRecordingHotkey { get; set; } = "Ctrl+Shift+P";
    public string StopRecordingHotkey { get; set; } = "Ctrl+Shift+S";

    public bool AutostartWithWindows { get; set; } = false;
    public bool RunAsAdministrator { get; set; } = false;
    public bool ShowNotifications { get; set; } = true;
    public string FfmpegPath { get; set; } = string.Empty;

    public string PostponedUpdateVersion { get; set; } = string.Empty;
    public DateTime? PostponedUpdateUntilUtc { get; set; }

    public AppSettings Clone() => new()
    {
        ScreenshotsFolder = ScreenshotsFolder,
        VideosFolder = VideosFolder,
        ImageFormat = ImageFormat,
        QuickSaveOnCtrlS = QuickSaveOnCtrlS,
        VideoFps = VideoFps,
        VideoQuality = VideoQuality,
        EncoderPreference = EncoderPreference,
        ShowCursorInVideo = ShowCursorInVideo,
        RecordSystemAudio = RecordSystemAudio,
        RecordMicrophone = RecordMicrophone,
        MicrophoneDeviceId = MicrophoneDeviceId,
        CaptureHotkey = CaptureHotkey,
        CaptureFallbackHotkey = CaptureFallbackHotkey,
        RecordFullscreenHotkey = RecordFullscreenHotkey,
        PauseRecordingHotkey = PauseRecordingHotkey,
        StopRecordingHotkey = StopRecordingHotkey,
        AutostartWithWindows = AutostartWithWindows,
        RunAsAdministrator = RunAsAdministrator,
        ShowNotifications = ShowNotifications,
        FfmpegPath = FfmpegPath,
        PostponedUpdateVersion = PostponedUpdateVersion,
        PostponedUpdateUntilUtc = PostponedUpdateUntilUtc
    };
}
