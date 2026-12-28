using NAudio.CoreAudioApi;
using NAudio.Wave;

namespace SeShotRec.Recording;

/// <summary>
/// Captures Windows system audio (WASAPI Loopback) and/or microphone (WASAPI Capture)
/// into WAV files for a single recording segment. Uses a silent playback pump on the
/// render device so WASAPI Loopback keeps delivering continuous frames during silence
/// without drifting out of sync with the video stream.
/// </summary>
public sealed class SegmentAudioRecorder : IDisposable
{
    private readonly object _sysLock = new();
    private readonly object _micLock = new();

    private MMDevice? _speakerDevice;
    private WasapiOut? _silencePump;
    private WasapiLoopbackCapture? _systemCapture;
    private WaveFileWriter? _systemWriter;
    private readonly TaskCompletionSource _sysStoppedTcs = new(TaskCreationOptions.RunContinuationsAsynchronously);

    private MMDevice? _micDevice;
    private WasapiCapture? _micCapture;
    private WaveFileWriter? _micWriter;
    private readonly TaskCompletionSource _micStoppedTcs = new(TaskCreationOptions.RunContinuationsAsynchronously);

    private bool _stopped;
    private bool _disposed;

    public string? SystemAudioPath { get; private set; }
    public string? MicAudioPath { get; private set; }
    public bool HasSystemAudio => SystemAudioPath is not null;
    public bool HasMicAudio => MicAudioPath is not null;

    public void Start(bool recordSystemAudio, bool recordMicrophone, string? micDeviceId, string baseSegmentPath)
    {
        if (recordSystemAudio)
        {
            TryStartSystemAudio($"{baseSegmentPath}_sys.wav");
        }

        if (recordMicrophone)
        {
            TryStartMicrophone(micDeviceId, $"{baseSegmentPath}_mic.wav");
        }
    }

    private void TryStartSystemAudio(string outputWav)
    {
        try
        {
            _speakerDevice = AudioDeviceService.ResolveDefaultSpeaker();
            if (_speakerDevice is null) return;

            // Start a silent WASAPI output stream so loopback never stalls on silent passages
            try
            {
                _silencePump = new WasapiOut(_speakerDevice, AudioClientShareMode.Shared, useEventSync: false, latency: 100);
                _silencePump.Init(new SilenceProvider(_speakerDevice.AudioClient.MixFormat));
                _silencePump.Play();
            }
            catch
            {
                _silencePump?.Dispose();
                _silencePump = null;
            }

            _systemCapture = new WasapiLoopbackCapture(_speakerDevice);
            _systemWriter = new WaveFileWriter(outputWav, _systemCapture.WaveFormat);

            _systemCapture.DataAvailable += (_, e) =>
            {
                lock (_sysLock)
                {
                    if (_systemWriter is not null && e.BytesRecorded > 0)
                    {
                        _systemWriter.Write(e.Buffer, 0, e.BytesRecorded);
                    }
                }
            };

            _systemCapture.RecordingStopped += (_, _) =>
            {
                lock (_sysLock)
                {
                    _systemWriter?.Flush();
                    _systemWriter?.Dispose();
                    _systemWriter = null;
                }
                _sysStoppedTcs.TrySetResult();
            };

            _systemCapture.StartRecording();
            SystemAudioPath = outputWav;
        }
        catch
        {
            CleanupSystem();
            SystemAudioPath = null;
        }
    }

    private void TryStartMicrophone(string? micDeviceId, string outputWav)
    {
        try
        {
            _micDevice = AudioDeviceService.ResolveMicrophone(micDeviceId);
            if (_micDevice is null) return;

            _micCapture = new WasapiCapture(_micDevice);
            _micWriter = new WaveFileWriter(outputWav, _micCapture.WaveFormat);

            _micCapture.DataAvailable += (_, e) =>
            {
                lock (_micLock)
                {
                    if (_micWriter is not null && e.BytesRecorded > 0)
                    {
                        _micWriter.Write(e.Buffer, 0, e.BytesRecorded);
                    }
                }
            };

            _micCapture.RecordingStopped += (_, _) =>
            {
                lock (_micLock)
                {
                    _micWriter?.Flush();
                    _micWriter?.Dispose();
                    _micWriter = null;
                }
                _micStoppedTcs.TrySetResult();
            };

            _micCapture.StartRecording();
            MicAudioPath = outputWav;
        }
        catch
        {
            CleanupMic();
            MicAudioPath = null;
        }
    }

    public async Task StopAsync()
    {
        if (_stopped) return;
        _stopped = true;

        var waits = new List<Task>();

        if (_systemCapture is not null)
        {
            try
            {
                _systemCapture.StopRecording();
                waits.Add(_sysStoppedTcs.Task);
            }
            catch
            {
                _sysStoppedTcs.TrySetResult();
            }
        }

        if (_micCapture is not null)
        {
            try
            {
                _micCapture.StopRecording();
                waits.Add(_micStoppedTcs.Task);
            }
            catch
            {
                _micStoppedTcs.TrySetResult();
            }
        }

        if (waits.Count > 0)
        {
            await Task.WhenAny(Task.WhenAll(waits), Task.Delay(3000));
        }

        CleanupSystem();
        CleanupMic();

        if (SystemAudioPath is not null && (!File.Exists(SystemAudioPath) || new FileInfo(SystemAudioPath).Length <= 64))
        {
            SystemAudioPath = null;
        }

        if (MicAudioPath is not null && (!File.Exists(MicAudioPath) || new FileInfo(MicAudioPath).Length <= 64))
        {
            MicAudioPath = null;
        }
    }

    private void CleanupSystem()
    {
        try { _silencePump?.Stop(); } catch { }
        try { _silencePump?.Dispose(); } catch { }
        _silencePump = null;

        try { _systemCapture?.Dispose(); } catch { }
        _systemCapture = null;

        lock (_sysLock)
        {
            try { _systemWriter?.Dispose(); } catch { }
            _systemWriter = null;
        }

        try { _speakerDevice?.Dispose(); } catch { }
        _speakerDevice = null;
    }

    private void CleanupMic()
    {
        try { _micCapture?.Dispose(); } catch { }
        _micCapture = null;

        lock (_micLock)
        {
            try { _micWriter?.Dispose(); } catch { }
            _micWriter = null;
        }

        try { _micDevice?.Dispose(); } catch { }
        _micDevice = null;
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        CleanupSystem();
        CleanupMic();
    }
}
