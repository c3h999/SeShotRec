namespace SeShotRec.Core.Models;

public enum VideoQualityPreset
{
    High,
    Medium,
    Compact
}

public enum EncoderPreference
{
    Auto,
    CpuX264
}

public sealed class RecordingOptions
{
    public required CaptureRegion Region { get; init; }
    public required string OutputPath { get; init; }
    public int Fps { get; init; } = 30;
    public VideoQualityPreset Quality { get; init; } = VideoQualityPreset.High;
    public EncoderPreference Encoder { get; init; } = EncoderPreference.Auto;
    public bool ShowCursor { get; init; } = true;
    public bool RecordSystemAudio { get; init; } = true;
    public bool RecordMicrophone { get; init; } = true;
    public string MicrophoneDeviceId { get; init; } = string.Empty;
}
