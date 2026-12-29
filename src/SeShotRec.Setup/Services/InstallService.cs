using System.Diagnostics;
using System.IO.Compression;
using System.Reflection;
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.Win32;

namespace SeShotRec.Setup.Services;

public sealed class InstallOptions
{
    public required string InstallDirectory { get; init; }
    public bool CreateDesktopShortcut { get; init; } = true;
    public bool CreateStartMenuShortcut { get; init; } = true;
    public bool EnableAutostart { get; init; }
    public bool InstallFfmpegIfMissing { get; init; }
}

public sealed class InstallService
{
    private const string EmbeddedPayloadName = "SeShotRec.Setup.Payload.SeShotRec-app.zip";
    private const string RunRegistryPath = @"Software\Microsoft\Windows\CurrentVersion\Run";
    private const string UninstallRegistryPath = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\SeShotRec";

    public static string CurrentVersionString
    {
        get
        {
            Version? v = Assembly.GetExecutingAssembly().GetName().Version;
            return v is not null ? $"{v.Major}.{v.Minor}.{v.Build}" : "1.0.0";
        }
    }

    public static bool IsAutostartEnabledInRegistry()
    {
        try
        {
            using RegistryKey? key = Registry.CurrentUser.OpenSubKey(RunRegistryPath, writable: false);
            return key?.GetValue("SeShotRec") is string s && !string.IsNullOrWhiteSpace(s);
        }
        catch
        {
            return false;
        }
    }

    public static string DefaultInstallDirectory =>
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Programs", "SeShotRec");

    public static string? FindInstalledFfmpeg()
    {
        string? pathEnv = Environment.GetEnvironmentVariable("PATH");
        if (!string.IsNullOrEmpty(pathEnv))
        {
            foreach (string dir in pathEnv.Split(';', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
            {
                try
                {
                    string candidate = Path.Combine(dir, "ffmpeg.exe");
                    if (File.Exists(candidate)) return candidate;
                }
                catch { }
            }
        }

        string localAppData = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        string wingetLink = Path.Combine(localAppData, "Microsoft", "WinGet", "Links", "ffmpeg.exe");
        if (File.Exists(wingetLink)) return wingetLink;

        string wingetPkgs = Path.Combine(localAppData, "Microsoft", "WinGet", "Packages");
        if (Directory.Exists(wingetPkgs))
        {
            try
            {
                foreach (string pkgDir in Directory.EnumerateDirectories(wingetPkgs, "*FFmpeg*"))
                {
                    string? found = Directory.EnumerateFiles(pkgDir, "ffmpeg.exe", SearchOption.AllDirectories).FirstOrDefault();
                    if (found is not null) return found;
                }
            }
            catch { }
        }

        return null;
    }

    public async Task<string> InstallAsync(InstallOptions options, IProgress<(int Percent, string Status)> progress)
    {
        string targetDir = Path.GetFullPath(options.InstallDirectory.Trim());
        Directory.CreateDirectory(targetDir);

        // 1. Close running SeShotRec instances
        progress.Report((10, "Остановка запущенных копий SeShotRec..."));
        await Task.Run(StopRunningSeShotRec);

        // 2. Deploy application files (from embedded zip or adjacent build directory)
        progress.Report((30, "Копирование файлов программы..."));
        await Task.Run(() => DeployPayload(targetDir));

        string installedExe = Path.Combine(targetDir, "SeShotRec.exe");
        if (!File.Exists(installedExe))
        {
            throw new FileNotFoundException(
                "Не найден пакет установки SeShotRec.exe. Соберите релиз через scripts\\build-release.ps1 или сначала выполните сборку проекта SeShotRec.");
        }

        // 3. Create shortcuts
        progress.Report((60, "Создание ярлыков..."));
        await Task.Run(() =>
        {
            if (options.CreateDesktopShortcut)
            {
                string desktopLnk = Path.Combine(
                    Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory),
                    "SeShotRec.lnk");
                ShortcutHelper.CreateShortcut(desktopLnk, installedExe, targetDir, "SeShotRec — Скриншоты и запись экрана");
            }

            if (options.CreateStartMenuShortcut)
            {
                string startMenuLnk = Path.Combine(
                    Environment.GetFolderPath(Environment.SpecialFolder.Programs),
                    "SeShotRec",
                    "SeShotRec.lnk");
                ShortcutHelper.CreateShortcut(startMenuLnk, installedExe, targetDir, "SeShotRec — Скриншоты и запись экрана");
            }
        });

        // 4. Register in Windows Installed Apps & optional Autostart
        progress.Report((75, "Регистрация в Windows..."));
        await Task.Run(() => RegisterInWindows(targetDir, installedExe, options.EnableAutostart));

        // 5. Optional FFmpeg install via winget
        if (options.InstallFfmpegIfMissing && FindInstalledFfmpeg() is null)
        {
            progress.Report((85, "Установка FFmpeg через winget..."));
            await TryInstallFfmpegViaWingetAsync();
        }

        progress.Report((100, "Установка завершена"));
        return installedExe;
    }

    private static void StopRunningSeShotRec()
    {
        foreach (Process proc in Process.GetProcessesByName("SeShotRec"))
        {
            using (proc)
            {
                try
                {
                    proc.Kill(entireProcessTree: true);
                    proc.WaitForExit(3000);
                }
                catch { }
            }
        }
    }

    private static void DeployPayload(string targetDir)
    {
        // Priority 1: Embedded ZIP payload (standalone GitHub Release installer)
        Assembly asm = Assembly.GetExecutingAssembly();
        using Stream? embeddedZip = asm.GetManifestResourceStream(EmbeddedPayloadName);
        if (embeddedZip is not null)
        {
            using var archive = new ZipArchive(embeddedZip, ZipArchiveMode.Read);
            archive.ExtractToDirectory(targetDir, overwriteFiles: true);
            return;
        }

        // Priority 2: Adjacent "app" folder or SeShotRec-app.zip next to Setup.exe
        string setupDir = AppContext.BaseDirectory;
        string adjacentZip = Path.Combine(setupDir, "SeShotRec-app.zip");
        if (File.Exists(adjacentZip))
        {
            ZipFile.ExtractToDirectory(adjacentZip, targetDir, overwriteFiles: true);
            return;
        }

        string adjacentAppDir = Path.Combine(setupDir, "app");
        if (Directory.Exists(adjacentAppDir) && File.Exists(Path.Combine(adjacentAppDir, "SeShotRec.exe")))
        {
            CopyDirectory(adjacentAppDir, targetDir);
            return;
        }

        // Priority 3: Local solution Release/Debug output (for convenient local testing)
        string? devOutput = FindLocalSolutionOutput(setupDir);
        if (devOutput is not null)
        {
            CopyDirectory(devOutput, targetDir);
            return;
        }

        throw new FileNotFoundException("Пакет файлов SeShotRec не найден рядом с установщиком.");
    }

    private static string? FindLocalSolutionOutput(string startDir)
    {
        DirectoryInfo? dir = new(startDir);
        for (int i = 0; i < 6 && dir is not null; i++)
        {
            string candidateRelease = Path.Combine(dir.FullName, "src", "SeShotRec", "bin", "Release", "net8.0-windows10.0.19041.0");
            if (File.Exists(Path.Combine(candidateRelease, "SeShotRec.exe")))
                return candidateRelease;

            string candidateDebug = Path.Combine(dir.FullName, "src", "SeShotRec", "bin", "Debug", "net8.0-windows10.0.19041.0");
            if (File.Exists(Path.Combine(candidateDebug, "SeShotRec.exe")))
                return candidateDebug;

            dir = dir.Parent;
        }
        return null;
    }

    private static void CopyDirectory(string sourceDir, string destinationDir)
    {
        Directory.CreateDirectory(destinationDir);

        foreach (string file in Directory.EnumerateFiles(sourceDir))
        {
            string destFile = Path.Combine(destinationDir, Path.GetFileName(file));
            File.Copy(file, destFile, overwrite: true);
        }

        foreach (string subDir in Directory.EnumerateDirectories(sourceDir))
        {
            string destSub = Path.Combine(destinationDir, Path.GetFileName(subDir));
            CopyDirectory(subDir, destSub);
        }
    }

    private static void RegisterInWindows(string installDir, string exePath, bool enableAutostart)
    {
        long totalBytes = Directory.EnumerateFiles(installDir, "*", SearchOption.AllDirectories)
            .Sum(f => new FileInfo(f).Length);
        int estimatedSizeKb = Math.Max(1, (int)(totalBytes / 1024));

        using (RegistryKey uninstallKey = Registry.CurrentUser.CreateSubKey(UninstallRegistryPath))
        {
            uninstallKey.SetValue("DisplayName", "SeShotRec");
            uninstallKey.SetValue("DisplayVersion", CurrentVersionString);
            uninstallKey.SetValue("Publisher", "SeShotRec");
            uninstallKey.SetValue("DisplayIcon", $"\"{exePath}\",0");
            uninstallKey.SetValue("InstallLocation", installDir);
            uninstallKey.SetValue("UninstallString", $"\"{exePath}\" --uninstall");
            uninstallKey.SetValue("EstimatedSize", estimatedSizeKb, RegistryValueKind.DWord);
            uninstallKey.SetValue("NoModify", 1, RegistryValueKind.DWord);
            uninstallKey.SetValue("NoRepair", 1, RegistryValueKind.DWord);
        }

        using RegistryKey? runKey = Registry.CurrentUser.OpenSubKey(RunRegistryPath, writable: true);
        if (runKey is not null)
        {
            if (enableAutostart)
                runKey.SetValue("SeShotRec", $"\"{exePath}\"");
            else
                runKey.DeleteValue("SeShotRec", throwOnMissingValue: false);
        }

        SyncAutostartInSettingsFile(enableAutostart);
    }

    private static void SyncAutostartInSettingsFile(bool enableAutostart)
    {
        try
        {
            string appDataDir = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData),
                "SeShotRec");
            Directory.CreateDirectory(appDataDir);
            string settingsPath = Path.Combine(appDataDir, "settings.json");

            JsonObject root;
            if (File.Exists(settingsPath))
            {
                string existing = File.ReadAllText(settingsPath);
                root = JsonNode.Parse(existing) as JsonObject ?? new JsonObject();
            }
            else
            {
                root = new JsonObject();
            }

            root["AutostartWithWindows"] = enableAutostart;

            string tmpPath = settingsPath + ".tmp";
            File.WriteAllText(tmpPath, root.ToJsonString(new JsonSerializerOptions { WriteIndented = true }));
            File.Move(tmpPath, settingsPath, overwrite: true);
        }
        catch
        {
            // Non-fatal; SeShotRec also syncs from HKCU\Run on startup
        }
    }

    private static async Task TryInstallFfmpegViaWingetAsync()
    {
        try
        {
            var psi = new ProcessStartInfo("winget")
            {
                UseShellExecute = false,
                CreateNoWindow = true
            };
            psi.ArgumentList.Add("install");
            psi.ArgumentList.Add("--id");
            psi.ArgumentList.Add("Gyan.FFmpeg.Essentials");
            psi.ArgumentList.Add("--exact");
            psi.ArgumentList.Add("--silent");
            psi.ArgumentList.Add("--accept-package-agreements");
            psi.ArgumentList.Add("--accept-source-agreements");

            using Process? proc = Process.Start(psi);
            if (proc is not null)
            {
                using var cts = new CancellationTokenSource(TimeSpan.FromMinutes(3));
                await proc.WaitForExitAsync(cts.Token);
            }
        }
        catch
        {
            // Non-fatal; user can install FFmpeg later or specify path in Settings
        }
    }
}
