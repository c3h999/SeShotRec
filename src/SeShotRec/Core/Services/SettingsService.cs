using System.Text.Json;
using System.Text.Json.Serialization;
using Microsoft.Win32;
using SeShotRec.Core.Models;

namespace SeShotRec.Core.Services;

public sealed class SettingsService
{
    private const string RunRegistryPath = @"Software\Microsoft\Windows\CurrentVersion\Run";
    private const string AppRegistryName = "SeShotRec";

    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        WriteIndented = true,
        DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingNull,
        Converters = { new JsonStringEnumConverter() }
    };

    private readonly string _settingsFilePath;
    private readonly bool _isCustomPath;

    public AppSettings Current { get; private set; }

    public SettingsService(string? settingsFilePathOverride = null)
    {
        _isCustomPath = !string.IsNullOrWhiteSpace(settingsFilePathOverride);
        if (_isCustomPath)
        {
            string? dir = Path.GetDirectoryName(settingsFilePathOverride!);
            if (!string.IsNullOrEmpty(dir)) Directory.CreateDirectory(dir);
            _settingsFilePath = settingsFilePathOverride!;
        }
        else
        {
            string appDataDir = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData),
                "SeShotRec");
            Directory.CreateDirectory(appDataDir);
            _settingsFilePath = Path.Combine(appDataDir, "settings.json");
        }

        Current = LoadInternal();
        SyncAutostartFromRegistry();
        EnsureSaveFoldersExist();
    }

    private AppSettings LoadInternal()
    {
        try
        {
            if (File.Exists(_settingsFilePath))
            {
                string json = File.ReadAllText(_settingsFilePath);
                var loaded = JsonSerializer.Deserialize<AppSettings>(json, JsonOptions);
                if (loaded is not null)
                {
                    Normalize(loaded);
                    return loaded;
                }
            }
        }
        catch
        {
            // Fall back to defaults on corrupted config
        }

        return new AppSettings();
    }

    public static void Normalize(AppSettings s)
    {
        // Migrate legacy single SaveFolder if present
        if (!string.IsNullOrWhiteSpace(s.SaveFolder))
        {
            if (string.IsNullOrWhiteSpace(s.ScreenshotsFolder))
                s.ScreenshotsFolder = s.SaveFolder;
            if (string.IsNullOrWhiteSpace(s.VideosFolder))
                s.VideosFolder = s.SaveFolder;
            s.SaveFolder = null;
        }

        if (string.IsNullOrWhiteSpace(s.ScreenshotsFolder))
            s.ScreenshotsFolder = DefaultScreenshotsFolder();

        if (string.IsNullOrWhiteSpace(s.VideosFolder))
            s.VideosFolder = DefaultVideosFolder();

        s.VideoFps = s.VideoFps >= 60 ? 60 : 30;
        s.ImageFormat = string.Equals(s.ImageFormat, "jpg", StringComparison.OrdinalIgnoreCase) ||
                        string.Equals(s.ImageFormat, "jpeg", StringComparison.OrdinalIgnoreCase)
            ? "jpg"
            : "png";
    }

    public void Save(AppSettings updated)
    {
        var copy = updated.Clone();
        Normalize(copy);

        Current = copy;
        EnsureSaveFoldersExist();
        WriteSettingsAtomically();
        ApplyAutostart(Current.AutostartWithWindows);
    }

    public void UpdateAudioPreferences(bool recordSystemAudio, bool recordMicrophone)
    {
        if (Current.RecordSystemAudio == recordSystemAudio &&
            Current.RecordMicrophone == recordMicrophone)
        {
            return;
        }

        Current.RecordSystemAudio = recordSystemAudio;
        Current.RecordMicrophone = recordMicrophone;

        try
        {
            WriteSettingsAtomically();
        }
        catch
        {
            // Keep in-memory state even if disk write transiently fails
        }
    }

    public void PostponeUpdate(string versionTag, TimeSpan duration)
    {
        Current.PostponedUpdateVersion = versionTag ?? string.Empty;
        Current.PostponedUpdateUntilUtc = DateTime.UtcNow.Add(duration);

        try
        {
            WriteSettingsAtomically();
        }
        catch
        {
            // Non-fatal
        }
    }

    public bool IsUpdatePostponed(string versionTag)
    {
        if (string.IsNullOrWhiteSpace(versionTag)) return false;
        if (!string.Equals(Current.PostponedUpdateVersion, versionTag, StringComparison.OrdinalIgnoreCase))
            return false;

        return Current.PostponedUpdateUntilUtc.HasValue &&
               DateTime.UtcNow < Current.PostponedUpdateUntilUtc.Value;
    }

    public void SyncAutostartFromRegistry()
    {
        if (_isCustomPath) return;

        bool regEnabled = IsAutostartEnabledInRegistry();
        if (Current.AutostartWithWindows == regEnabled)
            return;

        Current.AutostartWithWindows = regEnabled;
        try
        {
            WriteSettingsAtomically();
        }
        catch
        {
            // Non-fatal
        }
    }

    public static bool IsAutostartEnabledInRegistry()
    {
        try
        {
            using RegistryKey? key = Registry.CurrentUser.OpenSubKey(RunRegistryPath, writable: false);
            object? value = key?.GetValue(AppRegistryName);
            return value is string s && !string.IsNullOrWhiteSpace(s);
        }
        catch
        {
            return false;
        }
    }

    private void WriteSettingsAtomically()
    {
        string json = JsonSerializer.Serialize(Current, JsonOptions);
        string tmpPath = _settingsFilePath + ".tmp";
        File.WriteAllText(tmpPath, json);
        File.Move(tmpPath, _settingsFilePath, overwrite: true);
    }

    public void EnsureSaveFoldersExist()
    {
        try
        {
            Directory.CreateDirectory(Current.ScreenshotsFolder);
        }
        catch
        {
            Current.ScreenshotsFolder = DefaultScreenshotsFolder();
            Directory.CreateDirectory(Current.ScreenshotsFolder);
        }

        try
        {
            Directory.CreateDirectory(Current.VideosFolder);
        }
        catch
        {
            Current.VideosFolder = DefaultVideosFolder();
            Directory.CreateDirectory(Current.VideosFolder);
        }
    }

    public string BuildScreenshotPath(string? extensionOverride = null)
    {
        EnsureSaveFoldersExist();
        string ext = (extensionOverride ?? Current.ImageFormat).TrimStart('.').ToLowerInvariant();
        if (ext != "jpg" && ext != "jpeg" && ext != "png") ext = "png";
        string stamp = DateTime.Now.ToString("yyyy-MM-dd_HH-mm-ss");
        return EnsureUniquePath(Path.Combine(Current.ScreenshotsFolder, $"shot_{stamp}.{ext}"));
    }

    public string BuildVideoPath()
    {
        EnsureSaveFoldersExist();
        string stamp = DateTime.Now.ToString("yyyy-MM-dd_HH-mm-ss");
        return EnsureUniquePath(Path.Combine(Current.VideosFolder, $"rec_{stamp}.mp4"));
    }

    private static string DefaultScreenshotsFolder() =>
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyPictures), "SeShotRec");

    private static string DefaultVideosFolder() =>
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyVideos), "SeShotRec");

    private static string EnsureUniquePath(string path)
    {
        if (!File.Exists(path)) return path;
        string dir = Path.GetDirectoryName(path) ?? string.Empty;
        string name = Path.GetFileNameWithoutExtension(path);
        string ext = Path.GetExtension(path);
        for (int i = 1; i < 1000; i++)
        {
            string candidate = Path.Combine(dir, $"{name}_{i}{ext}");
            if (!File.Exists(candidate)) return candidate;
        }
        return Path.Combine(dir, $"{name}_{Guid.NewGuid():N}{ext}");
    }

    private static void ApplyAutostart(bool enable)
    {
        try
        {
            using RegistryKey? key = Registry.CurrentUser.OpenSubKey(RunRegistryPath, writable: true);
            if (key is null) return;

            if (enable)
            {
                string? exePath = Environment.ProcessPath;
                if (!string.IsNullOrEmpty(exePath))
                {
                    key.SetValue(AppRegistryName, $"\"{exePath}\"");
                }
            }
            else
            {
                key.DeleteValue(AppRegistryName, throwOnMissingValue: false);
            }
        }
        catch
        {
            // Non-fatal if registry access is restricted
        }
    }
}
