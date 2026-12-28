using NAudio.CoreAudioApi;

namespace SeShotRec.Recording;

public sealed record AudioDeviceInfo(string Id, string FriendlyName);

public static class AudioDeviceService
{
    public static IReadOnlyList<AudioDeviceInfo> GetMicrophones()
    {
        var list = new List<AudioDeviceInfo>
        {
            new(string.Empty, "Микрофон по умолчанию")
        };

        try
        {
            using var enumerator = new MMDeviceEnumerator();
            MMDeviceCollection devices = enumerator.EnumerateAudioEndPoints(DataFlow.Capture, DeviceState.Active);
            foreach (MMDevice dev in devices)
            {
                using (dev)
                {
                    list.Add(new AudioDeviceInfo(dev.ID, dev.FriendlyName));
                }
            }
        }
        catch
        {
            // Return default entry if audio subsystem is unavailable
        }

        return list;
    }

    public static MMDevice? ResolveMicrophone(string? deviceId)
    {
        try
        {
            using var enumerator = new MMDeviceEnumerator();
            if (!string.IsNullOrWhiteSpace(deviceId))
            {
                try
                {
                    MMDevice specific = enumerator.GetDevice(deviceId);
                    if (specific.State == DeviceState.Active)
                        return specific;
                    specific.Dispose();
                }
                catch
                {
                    // Fall back to default microphone
                }
            }

            if (enumerator.HasDefaultAudioEndpoint(DataFlow.Capture, Role.Communications))
                return enumerator.GetDefaultAudioEndpoint(DataFlow.Capture, Role.Communications);

            if (enumerator.HasDefaultAudioEndpoint(DataFlow.Capture, Role.Multimedia))
                return enumerator.GetDefaultAudioEndpoint(DataFlow.Capture, Role.Multimedia);
        }
        catch
        {
            // No active microphone
        }
        return null;
    }

    public static MMDevice? ResolveDefaultSpeaker()
    {
        try
        {
            using var enumerator = new MMDeviceEnumerator();
            if (enumerator.HasDefaultAudioEndpoint(DataFlow.Render, Role.Multimedia))
                return enumerator.GetDefaultAudioEndpoint(DataFlow.Render, Role.Multimedia);
        }
        catch
        {
            // No active output device
        }
        return null;
    }
}
