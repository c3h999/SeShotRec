using System.Diagnostics;
using SeShotRec.Core.Models;

namespace SeShotRec.Recording;

public sealed class FfmpegProcessManager
{
    private readonly object _cacheLock = new();
    private string? _cachedEncoder;
    private string? _cachedEncoderFfmpegPath;
    private string? _cachedFfmpegPath;

    public string? ResolveFfmpegPath(string? configuredPath = null)
    {
        if (!string.IsNullOrWhiteSpace(configuredPath))
        {
            string trimmed = configuredPath.Trim();
            if (File.Exists(trimmed))
                return trimmed;
        }

        lock (_cacheLock)
        {
            if (!string.IsNullOrWhiteSpace(_cachedFfmpegPath) && File.Exists(_cachedFfmpegPath))
                return _cachedFfmpegPath;
        }

        string? resolved = FindFfmpegOnSystem();
        if (!string.IsNullOrEmpty(resolved))
        {
            lock (_cacheLock)
            {
                _cachedFfmpegPath = resolved;
            }
        }
        return resolved;
    }

    public Task<string?> ResolveFfmpegPathAsync(string? configuredPath = null) =>
        Task.Run(() => ResolveFfmpegPath(configuredPath));

    private static string? FindFfmpegOnSystem()
    {
        // 1. Alongside executable
        string localCandidate = Path.Combine(AppContext.BaseDirectory, "ffmpeg.exe");
        if (File.Exists(localCandidate))
            return localCandidate;

        string localSub = Path.Combine(AppContext.BaseDirectory, "ffmpeg", "ffmpeg.exe");
        if (File.Exists(localSub))
            return localSub;

        // 2. PATH environment variable
        string? pathEnv = Environment.GetEnvironmentVariable("PATH");
        if (!string.IsNullOrEmpty(pathEnv))
        {
            foreach (string dir in pathEnv.Split(';', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
            {
                try
                {
                    string candidate = Path.Combine(dir, "ffmpeg.exe");
                    if (File.Exists(candidate))
                        return candidate;
                }
                catch { }
            }
        }

        // 3. Common WinGet installation paths (works even before Explorer reloads PATH)
        string localAppData = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        string wingetLink = Path.Combine(localAppData, "Microsoft", "WinGet", "Links", "ffmpeg.exe");
        if (File.Exists(wingetLink))
            return wingetLink;

        string wingetPkgs = Path.Combine(localAppData, "Microsoft", "WinGet", "Packages");
        if (Directory.Exists(wingetPkgs))
        {
            try
            {
                foreach (string pkgDir in Directory.EnumerateDirectories(wingetPkgs, "*FFmpeg*"))
                {
                    string? found = Directory.EnumerateFiles(pkgDir, "ffmpeg.exe", SearchOption.AllDirectories)
                        .FirstOrDefault();
                    if (found is not null)
                        return found;
                }
            }
            catch { }
        }

        return null;
    }

    public void InvalidateEncoderCache()
    {
        lock (_cacheLock)
        {
            _cachedEncoder = null;
            _cachedEncoderFfmpegPath = null;
        }
    }

    public async Task<string> SelectBestVideoEncoderAsync(string ffmpegPath, EncoderPreference preference)
    {
        if (preference == EncoderPreference.CpuX264)
            return "libx264";

        lock (_cacheLock)
        {
            if (!string.IsNullOrEmpty(_cachedEncoder) &&
                string.Equals(_cachedEncoderFfmpegPath, ffmpegPath, StringComparison.OrdinalIgnoreCase))
            {
                return _cachedEncoder;
            }
        }

        string[] hwCandidates = ["h264_nvenc", "h264_qsv", "h264_amf"];
        string selected = "libx264";

        foreach (string encoder in hwCandidates)
        {
            if (await ProbeEncoderAsync(ffmpegPath, encoder))
            {
                selected = encoder;
                break;
            }
        }

        lock (_cacheLock)
        {
            _cachedEncoder = selected;
            _cachedEncoderFfmpegPath = ffmpegPath;
        }
        return selected;
    }

    private static async Task<bool> ProbeEncoderAsync(string ffmpegPath, string encoder)
    {
        try
        {
            string[] args =
            [
                "-hide_banner", "-loglevel", "error",
                "-f", "lavfi", "-i", "color=c=black:s=128x128:d=0.1",
                "-frames:v", "1",
                "-c:v", encoder,
                "-f", "null", "-"
            ];

            using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(4));
            var (exitCode, _) = await RunToCompletionAsync(ffmpegPath, args, cts.Token);
            return exitCode == 0;
        }
        catch
        {
            return false;
        }
    }

    public static IReadOnlyList<string> BuildEncoderArgsList(string encoder, VideoQualityPreset quality)
    {
        return encoder switch
        {
            "h264_nvenc" => quality switch
            {
                VideoQualityPreset.High => ["-c:v", "h264_nvenc", "-preset", "p4", "-rc", "vbr", "-cq", "19", "-b:v", "0"],
                VideoQualityPreset.Medium => ["-c:v", "h264_nvenc", "-preset", "p4", "-rc", "vbr", "-cq", "24", "-b:v", "0"],
                _ => ["-c:v", "h264_nvenc", "-preset", "p3", "-rc", "vbr", "-cq", "29", "-b:v", "0"]
            },
            "h264_qsv" => quality switch
            {
                VideoQualityPreset.High => ["-c:v", "h264_qsv", "-preset", "fast", "-global_quality", "20"],
                VideoQualityPreset.Medium => ["-c:v", "h264_qsv", "-preset", "fast", "-global_quality", "25"],
                _ => ["-c:v", "h264_qsv", "-preset", "veryfast", "-global_quality", "30"]
            },
            "h264_amf" => quality switch
            {
                VideoQualityPreset.High => ["-c:v", "h264_amf", "-quality", "balanced", "-rc", "cqp", "-qp_i", "20", "-qp_p", "22"],
                VideoQualityPreset.Medium => ["-c:v", "h264_amf", "-quality", "speed", "-rc", "cqp", "-qp_i", "25", "-qp_p", "27"],
                _ => ["-c:v", "h264_amf", "-quality", "speed", "-rc", "cqp", "-qp_i", "30", "-qp_p", "32"]
            },
            _ => quality switch
            {
                VideoQualityPreset.High => ["-c:v", "libx264", "-preset", "veryfast", "-crf", "19"],
                VideoQualityPreset.Medium => ["-c:v", "libx264", "-preset", "veryfast", "-crf", "24"],
                _ => ["-c:v", "libx264", "-preset", "ultrafast", "-crf", "29"]
            }
        };
    }

    public static string BuildEncoderArgs(string encoder, VideoQualityPreset quality) =>
        string.Join(' ', BuildEncoderArgsList(encoder, quality));

    public static async Task<(int ExitCode, string StdErr)> RunToCompletionAsync(
        string ffmpegPath,
        IEnumerable<string> arguments,
        CancellationToken ct = default)
    {
        var psi = new ProcessStartInfo
        {
            FileName = ffmpegPath,
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardOutput = false,
            RedirectStandardError = true
        };

        foreach (string arg in arguments)
        {
            psi.ArgumentList.Add(arg);
        }

        using var proc = Process.Start(psi) ?? throw new InvalidOperationException("Не удалось запустить FFmpeg.");
        Task<string> stderrTask = proc.StandardError.ReadToEndAsync(ct);

        try
        {
            await proc.WaitForExitAsync(ct);
        }
        catch (OperationCanceledException)
        {
            try { if (!proc.HasExited) proc.Kill(entireProcessTree: true); } catch { }
            throw;
        }

        string stderr = await stderrTask;
        return (proc.ExitCode, stderr);
    }
}
