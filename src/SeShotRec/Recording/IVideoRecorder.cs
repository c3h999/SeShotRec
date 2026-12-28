using SeShotRec.Core.Models;

namespace SeShotRec.Recording;

public interface IVideoRecorder : IDisposable
{
    bool IsRecording { get; }
    bool IsPaused { get; }
    TimeSpan Elapsed { get; }

    event Action<string>? ErrorOccurred;
    event Action<string>? UnexpectedStop;

    Task StartAsync(RecordingOptions options, string? configuredFfmpegPath = null);
    Task PauseAsync();
    Task ResumeAsync();
    Task<string> StopAsync();
    Task CancelAsync();
}
