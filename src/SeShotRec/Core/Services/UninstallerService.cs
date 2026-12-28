using System.Diagnostics;
using Microsoft.Win32;

namespace SeShotRec.Core.Services;

public static class UninstallerService
{
    public const string RunRegistryPath = @"Software\Microsoft\Windows\CurrentVersion\Run";
    public const string UninstallRegistryPath = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\SeShotRec";
    public const string AppRegistryName = "SeShotRec";

    public static string DefaultInstallFolder =>
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Programs", "SeShotRec");

    public static string? GetRegisteredInstallLocation()
    {
        try
        {
            using RegistryKey? key = Registry.CurrentUser.OpenSubKey(UninstallRegistryPath, writable: false);
            return key?.GetValue("InstallLocation") as string;
        }
        catch
        {
            return null;
        }
    }

    public static bool IsSafeInstallDirectory(string? dir)
    {
        if (string.IsNullOrWhiteSpace(dir)) return false;

        try
        {
            string full = Path.GetFullPath(dir).TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
            if (string.IsNullOrEmpty(full) || full.Length <= 3) return false; // Never drive root

            // Never delete a source/dev repository directory
            if (Directory.Exists(full))
            {
                if (Directory.EnumerateFiles(full, "*.csproj").Any() ||
                    Directory.EnumerateFiles(full, "*.sln").Any())
                {
                    return false;
                }
            }

            string? parent = Path.GetDirectoryName(full);
            if (!string.IsNullOrEmpty(parent) &&
                (full.Contains(@"\bin\Release\", StringComparison.OrdinalIgnoreCase) ||
                 full.Contains(@"\bin\Debug\", StringComparison.OrdinalIgnoreCase)))
            {
                return false;
            }

            // Must either match DefaultInstallFolder or explicitly end with "SeShotRec"
            string folderName = Path.GetFileName(full);
            return string.Equals(folderName, "SeShotRec", StringComparison.OrdinalIgnoreCase);
        }
        catch
        {
            return false;
        }
    }

    public static void PerformUninstall(bool removeUserSettings)
    {
        string? registeredInstallDir = GetRegisteredInstallLocation();

        // 1. Remove Windows Autostart entry
        try
        {
            using RegistryKey? runKey = Registry.CurrentUser.OpenSubKey(RunRegistryPath, writable: true);
            runKey?.DeleteValue(AppRegistryName, throwOnMissingValue: false);
        }
        catch { }

        // 2. Remove Windows Installed Apps (Uninstall) registry entry
        try
        {
            Registry.CurrentUser.DeleteSubKeyTree(UninstallRegistryPath, throwOnMissingSubKey: false);
        }
        catch { }

        // 3. Remove Desktop shortcut
        TryDeleteFile(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), "SeShotRec.lnk"));

        // 4. Remove Start Menu shortcut folder
        TryDeleteDirectory(Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.Programs),
            "SeShotRec"));

        // 5. Remove orphaned temp recording folders
        try
        {
            foreach (string dir in Directory.EnumerateDirectories(Path.GetTempPath(), "SeShotRec_*"))
            {
                TryDeleteDirectory(dir);
            }
        }
        catch { }

        // 6. Optionally remove %AppData%\SeShotRec settings
        if (removeUserSettings)
        {
            TryDeleteDirectory(Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData),
                "SeShotRec"));
        }

        // 7. Determine safe installation folder to clean up after process exits
        string? currentExeDir = Path.GetDirectoryName(Environment.ProcessPath);
        var foldersToClean = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        if (IsSafeInstallDirectory(registeredInstallDir) && Directory.Exists(registeredInstallDir))
            foldersToClean.Add(Path.GetFullPath(registeredInstallDir!));

        if (IsSafeInstallDirectory(DefaultInstallFolder) && Directory.Exists(DefaultInstallFolder))
            foldersToClean.Add(Path.GetFullPath(DefaultInstallFolder));

        if (IsSafeInstallDirectory(currentExeDir) && Directory.Exists(currentExeDir))
            foldersToClean.Add(Path.GetFullPath(currentExeDir!));

        foreach (string folder in foldersToClean)
        {
            if (currentExeDir is not null &&
                string.Equals(Path.GetFullPath(currentExeDir).TrimEnd('\\'), folder.TrimEnd('\\'), StringComparison.OrdinalIgnoreCase))
            {
                ScheduleDelayedDirectoryDelete(folder);
            }
            else
            {
                TryDeleteDirectory(folder);
            }
        }
    }

    private static void ScheduleDelayedDirectoryDelete(string folderPath)
    {
        try
        {
            // Pass path via environment variable (zero string interpolation -> immune to shell metacharacters)
            var psi = new ProcessStartInfo("powershell.exe")
            {
                UseShellExecute = false,
                CreateNoWindow = true,
                WindowStyle = ProcessWindowStyle.Hidden
            };
            psi.Environment["SESHOTREC_UNINSTALL_DIR"] = folderPath;
            psi.ArgumentList.Add("-NoProfile");
            psi.ArgumentList.Add("-NonInteractive");
            psi.ArgumentList.Add("-WindowStyle");
            psi.ArgumentList.Add("Hidden");
            psi.ArgumentList.Add("-Command");
            psi.ArgumentList.Add("Start-Sleep -Seconds 2; if ($env:SESHOTREC_UNINSTALL_DIR) { Remove-Item -LiteralPath $env:SESHOTREC_UNINSTALL_DIR -Recurse -Force -ErrorAction SilentlyContinue }");
            Process.Start(psi);
        }
        catch { }
    }

    private static void TryDeleteFile(string path)
    {
        try { if (File.Exists(path)) File.Delete(path); } catch { }
    }

    private static void TryDeleteDirectory(string path)
    {
        try { if (Directory.Exists(path)) Directory.Delete(path, recursive: true); } catch { }
    }
}
