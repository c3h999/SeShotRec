using System.Diagnostics;
using System.Globalization;
using System.Text;
using SeShotRec.Core.Models;

namespace SeShotRec.Recording;

public sealed class FfmpegVideoRecorder : IVideoRecorder
{
    private const string TempFolderPrefix = "SeShotRec_";

    private sealed record SegmentRecord(string VideoPath, string? SystemAudioPath, string? MicAudioPath);

    private readonly FfmpegProcessManager _ffmpegManager;
    private readonly Stopwatch _stopwatch = new();
    private readonly List<SegmentRecord> _segments = [];
    private readonly SemaphoreSlim _stateLock = new(1, 1);

    private RecordingOptions? _options;
    private string? _ffmpegPath;
    private string? _selectedEncoder;
    private string? _tempDir;
    private int _segmentIndex;

    private Process? _activeFfmpeg;
    private readonly object _stderrLock = new();
    private StringBuilder _activeStdErr = new();
    private SegmentAudioRecorder? _activeAudio;
    private string? _currentVideoPath;
    private volatile bool _stoppingSegment;
    private bool _disposed;

    public bool IsRecording { get; private set; }
    public bool IsPaused { get; private set; }
    public TimeSpan Elapsed => _stopwatch.Elapsed;

    public event Action<string>? ErrorOccurred;
    public event Action<string>? UnexpectedStop;

    public FfmpegVideoRecorder(FfmpegProcessManager ffmpegManager)
    {
        _ffmpegManager = ffmpegManager;
    }

    public static void CleanupOrphanedTempDirectories()
    {
        try
        {
            string tempRoot = Path.GetTempPath();
            foreach (string dir in Directory.EnumerateDirectories(tempRoot, $"{TempFolderPrefix}*"))
            {
                try
                {
                    Directory.Delete(dir, recursive: true);
                }
                catch
                {
                    // Skip locked directories
                }
            }
        }
        catch
        {
            // Non-fatal
        }
    }

    public async Task StartAsync(RecordingOptions options, string? configuredFfmpegPath = null)
    {
        ObjectDisposedException.ThrowIf(_disposed, this);

        await _stateLock.WaitAsync();
        try
        {
            if (IsRecording)
                throw new InvalidOperationException("Запись уже запущена.");

            _ffmpegPath = await _ffmpegManager.ResolveFfmpegPathAsync(configuredFfmpegPath);
            if (string.IsNullOrEmpty(_ffmpegPath))
            {
                throw new FileNotFoundException(
                    "FFmpeg не найден. Установите FFmpeg (winget install Gyan.FFmpeg.Essentials) или укажите путь к ffmpeg.exe в настройках.");
            }

            _options = options;
            _selectedEncoder = await _ffmpegManager.SelectBestVideoEncoderAsync(_ffmpegPath, options.Encoder);

            _tempDir = Path.Combine(Path.GetTempPath(), $"{TempFolderPrefix}{Guid.NewGuid():N}");
            Directory.CreateDirectory(_tempDir);
            _segments.Clear();
            _segmentIndex = 0;

            _stopwatch.Reset();
            StartSegmentInternal();
            _stopwatch.Start();

            IsRecording = true;
            IsPaused = false;
        }
        finally
        {
            _stateLock.Release();
        }
    }

    public async Task PauseAsync()
    {
        if (_disposed) return;
        await _stateLock.WaitAsync();
        try
        {
            if (!IsRecording || IsPaused) return;
            _stopwatch.Stop();
            await StopCurrentSegmentInternalAsync();
            IsPaused = true;
        }
        finally
        {
            _stateLock.Release();
        }
    }

    public async Task ResumeAsync()
    {
        ObjectDisposedException.ThrowIf(_disposed, this);
        await _stateLock.WaitAsync();
        try
        {
            if (!IsRecording || !IsPaused) return;
            StartSegmentInternal();
            _stopwatch.Start();
            IsPaused = false;
        }
        finally
        {
            _stateLock.Release();
        }
    }

    public async Task<string> StopAsync()
    {
        await _stateLock.WaitAsync();
        try
        {
            if (!IsRecording || _options is null || _ffmpegPath is null)
                throw new InvalidOperationException("Запись не активна.");

            _stopwatch.Stop();
            if (!IsPaused)
            {
                await StopCurrentSegmentInternalAsync();
            }

            IsRecording = false;
            IsPaused = false;

            string outputPath = _options.OutputPath;
            string? outDir = Path.GetDirectoryName(outputPath);
            if (!string.IsNullOrEmpty(outDir))
            {
                Directory.CreateDirectory(outDir);
            }

            var validSegments = _segments
                .Where(s => File.Exists(s.VideoPath) && new FileInfo(s.VideoPath).Length > 0)
                .ToList();

            if (validSegments.Count == 0)
            {
                string detail = ReadStdErrSnapshot();
                throw new InvalidOperationException(
                    $"Не удалось записать видеопоток.{(string.IsNullOrWhiteSpace(detail) ? "" : $"\n{detail}")}");
            }

            if (validSegments.Count == 1)
            {
                await MuxSegmentAsync(validSegments[0], outputPath, addFastStart: true);
            }
            else
            {
                var muxedPaths = new List<string>(validSegments.Count);
                for (int i = 0; i < validSegments.Count; i++)
                {
                    string muxed = Path.Combine(_tempDir!, $"muxed_{i:D3}.mp4");
                    await MuxSegmentAsync(validSegments[i], muxed, addFastStart: false);
                    muxedPaths.Add(muxed);
                }

                string listFile = Path.Combine(_tempDir!, "concat.txt");
                var sb = new StringBuilder();
                foreach (string p in muxedPaths)
                {
                    // FFmpeg concat demuxer prefers forward slashes and escaped single quotes
                    string normalized = p.Replace('\\', '/').Replace("'", "'\\''");
                    sb.AppendLine($"file '{normalized}'");
                }
                await File.WriteAllTextAsync(listFile, sb.ToString(), new UTF8Encoding(encoderShouldEmitUTF8Identifier: false));

                string[] concatArgs =
                [
                    "-y", "-hide_banner", "-loglevel", "error",
                    "-f", "concat", "-safe", "0", "-i", listFile,
                    "-c", "copy", "-movflags", "+faststart",
                    outputPath
                ];

                var (code, err) = await FfmpegProcessManager.RunToCompletionAsync(_ffmpegPath, concatArgs);
                if (code != 0)
                {
                    throw new InvalidOperationException($"Ошибка склейки видео (код {code}): {err}");
                }
            }

            return outputPath;
        }
        finally
        {
            CleanupTempDir();
            _stateLock.Release();
        }
    }

    public async Task CancelAsync()
    {
        await _stateLock.WaitAsync();
        try
        {
            _stopwatch.Stop();
            await StopCurrentSegmentInternalAsync();
            IsRecording = false;
            IsPaused = false;
            _segments.Clear();
        }
        finally
        {
            CleanupTempDir();
            _stateLock.Release();
        }
    }

    private void StartSegmentInternal()
    {
        if (_options is null || _ffmpegPath is null || _selectedEncoder is null || _tempDir is null)
            throw new InvalidOperationException("Recorder not initialized.");

        string segBase = Path.Combine(_tempDir, $"seg_{_segmentIndex:D3}");
        _segmentIndex++;

        string videoPath = $"{segBase}_v.mp4";
        _currentVideoPath = videoPath;
        _stoppingSegment = false;

        var reg = _options.Region;
        string fpsStr = _options.Fps.ToString(CultureInfo.InvariantCulture);

        var psi = new ProcessStartInfo
        {
            FileName = _ffmpegPath,
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardInput = true,
            RedirectStandardOutput = false, // Avoid unread stdout pipe deadlock
            RedirectStandardError = true
        };

        string[] inputArgs =
        [
            "-y", "-hide_banner", "-loglevel", "warning",
            "-f", "gdigrab",
            "-framerate", fpsStr,
            "-draw_mouse", _options.ShowCursor ? "1" : "0",
            "-offset_x", reg.X.ToString(CultureInfo.InvariantCulture),
            "-offset_y", reg.Y.ToString(CultureInfo.InvariantCulture),
            "-video_size", $"{reg.Width}x{reg.Height}",
            "-i", "desktop",
            "-vf", "format=yuv420p"
        ];

        foreach (string a in inputArgs) psi.ArgumentList.Add(a);
        foreach (string a in FfmpegProcessManager.BuildEncoderArgsList(_selectedEncoder, _options.Quality)) psi.ArgumentList.Add(a);
        psi.ArgumentList.Add("-r");
        psi.ArgumentList.Add(fpsStr);
        psi.ArgumentList.Add(videoPath);

        lock (_stderrLock)
        {
            _activeStdErr = new StringBuilder();
        }

        var proc = new Process { StartInfo = psi, EnableRaisingEvents = true };
        proc.ErrorDataReceived += (_, e) =>
        {
            if (e.Data is not null)
            {
                lock (_stderrLock)
                {
                    if (_activeStdErr.Length < 16_384)
                        _activeStdErr.AppendLine(e.Data);
                }
            }
        };

        proc.Exited += (_, _) =>
        {
            if (_stoppingSegment || _disposed) return;

            int exitCode;
            try
            {
                exitCode = proc.ExitCode;
            }
            catch
            {
                return;
            }

            if (IsRecording && !IsPaused && exitCode != 0)
            {
                string err = ReadStdErrSnapshot();
                UnexpectedStop?.Invoke($"FFmpeg завершился неожиданно (код {exitCode}).{(string.IsNullOrWhiteSpace(err) ? "" : $"\n{err}")}");
            }
        };

        // Start audio capture simultaneously with FFmpeg
        _activeAudio = new SegmentAudioRecorder();
        _activeAudio.Start(_options.RecordSystemAudio, _options.RecordMicrophone, _options.MicrophoneDeviceId, segBase);

        if (!proc.Start())
        {
            _activeAudio.Dispose();
            _activeAudio = null;
            proc.Dispose();
            throw new InvalidOperationException("Не удалось запустить процесс FFmpeg.");
        }

        proc.BeginErrorReadLine();
        _activeFfmpeg = proc;
    }

    private async Task StopCurrentSegmentInternalAsync()
    {
        _stoppingSegment = true;

        Process? proc = _activeFfmpeg;
        SegmentAudioRecorder? audio = _activeAudio;
        string? videoPath = _currentVideoPath;

        _activeFfmpeg = null;
        _activeAudio = null;
        _currentVideoPath = null;

        Task audioStopTask = audio is not null ? audio.StopAsync() : Task.CompletedTask;

        if (proc is not null)
        {
            try
            {
                if (!proc.HasExited)
                {
                    await proc.StandardInput.WriteLineAsync("q");
                    await proc.StandardInput.FlushAsync();

                    using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(8));
                    try
                    {
                        await proc.WaitForExitAsync(cts.Token);
                    }
                    catch (OperationCanceledException)
                    {
                        try { proc.Kill(entireProcessTree: true); } catch { }
                    }
                }
            }
            catch
            {
                try { if (!proc.HasExited) proc.Kill(entireProcessTree: true); } catch { }
            }
            finally
            {
                proc.Dispose();
            }
        }

        await audioStopTask;

        string? sysPath = audio?.SystemAudioPath;
        string? micPath = audio?.MicAudioPath;
        audio?.Dispose();

        if (!string.IsNullOrEmpty(videoPath))
        {
            _segments.Add(new SegmentRecord(videoPath, sysPath, micPath));
        }
    }

    private async Task MuxSegmentAsync(SegmentRecord seg, string targetPath, bool addFastStart)
    {
        bool hasSys = !string.IsNullOrEmpty(seg.SystemAudioPath) && File.Exists(seg.SystemAudioPath);
        bool hasMic = !string.IsNullOrEmpty(seg.MicAudioPath) && File.Exists(seg.MicAudioPath);

        if (!hasSys && !hasMic)
        {
            if (addFastStart)
            {
                string[] remuxArgs =
                [
                    "-y", "-hide_banner", "-loglevel", "error",
                    "-i", seg.VideoPath,
                    "-c", "copy", "-movflags", "+faststart",
                    targetPath
                ];
                var (code, _) = await FfmpegProcessManager.RunToCompletionAsync(_ffmpegPath!, remuxArgs);
                if (code != 0)
                {
                    File.Copy(seg.VideoPath, targetPath, overwrite: true);
                }
            }
            else
            {
                File.Copy(seg.VideoPath, targetPath, overwrite: true);
            }
            return;
        }

        var args = new List<string> { "-y", "-hide_banner", "-loglevel", "error" };

        if (hasSys && hasMic)
        {
            args.AddRange([
                "-i", seg.VideoPath,
                "-i", seg.SystemAudioPath!,
                "-i", seg.MicAudioPath!,
                "-filter_complex",
                "[1:a]aresample=48000,aformat=channel_layouts=stereo[s];" +
                "[2:a]aresample=48000,aformat=channel_layouts=stereo[m];" +
                "[s][m]amix=inputs=2:duration=longest:dropout_transition=0:normalize=0,alimiter=limit=0.95[aout]",
                "-map", "0:v:0", "-map", "[aout]",
                "-c:v", "copy", "-c:a", "aac", "-b:a", "192k", "-shortest"
            ]);
        }
        else
        {
            string audioPath = hasSys ? seg.SystemAudioPath! : seg.MicAudioPath!;
            args.AddRange([
                "-i", seg.VideoPath,
                "-i", audioPath,
                "-map", "0:v:0", "-map", "1:a:0",
                "-c:v", "copy", "-c:a", "aac", "-b:a", "192k",
                "-ar", "48000", "-ac", "2", "-shortest"
            ]);
        }

        if (addFastStart)
        {
            args.Add("-movflags");
            args.Add("+faststart");
        }
        args.Add(targetPath);

        var (exitCode, stderr) = await FfmpegProcessManager.RunToCompletionAsync(_ffmpegPath!, args);
        if (exitCode != 0)
        {
            File.Copy(seg.VideoPath, targetPath, overwrite: true);
            ErrorOccurred?.Invoke($"Видео сохранено без звука из-за ошибки микширования: {stderr}");
        }
    }

    private string ReadStdErrSnapshot()
    {
        lock (_stderrLock)
        {
            return _activeStdErr.ToString().Trim();
        }
    }

    private void CleanupTempDir()
    {
        if (string.IsNullOrEmpty(_tempDir)) return;
        try
        {
            if (Directory.Exists(_tempDir))
                Directory.Delete(_tempDir, recursive: true);
        }
        catch
        {
            // Non-fatal
        }
        _tempDir = null;
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        _stoppingSegment = true;

        try
        {
            if (_activeFfmpeg is not null)
            {
                try { if (!_activeFfmpeg.HasExited) _activeFfmpeg.Kill(entireProcessTree: true); } catch { }
                _activeFfmpeg.Dispose();
                _activeFfmpeg = null;
            }
        }
        catch { }

        try { _activeAudio?.Dispose(); } catch { }
        _activeAudio = null;

        CleanupTempDir();
        _stateLock.Dispose();
    }
}
