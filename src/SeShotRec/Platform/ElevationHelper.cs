using System.ComponentModel;
using System.Diagnostics;
using System.Security.Principal;

namespace SeShotRec.Platform;

public static class ElevationHelper
{
    public const string ElevatedRestartArg = "--elevated-restart";

    public static bool IsRunningAsAdministrator()
    {
        try
        {
            using WindowsIdentity identity = WindowsIdentity.GetCurrent();
            var principal = new WindowsPrincipal(identity);
            return principal.IsInRole(WindowsBuiltInRole.Administrator);
        }
        catch
        {
            return false;
        }
    }

    /// <summary>
    /// Relaunches the current executable with standard Windows UAC elevation ("runas").
    /// Returns true if the elevated process started, or false if the user cancelled UAC.
    /// </summary>
    public static bool TryRestartAsAdministrator()
    {
        string? exePath = Environment.ProcessPath;
        if (string.IsNullOrEmpty(exePath) || !File.Exists(exePath))
            return false;

        try
        {
            var psi = new ProcessStartInfo
            {
                FileName = exePath,
                Arguments = ElevatedRestartArg,
                UseShellExecute = true,
                Verb = "runas"
            };
            Process? proc = Process.Start(psi);
            return proc is not null;
        }
        catch (Win32Exception ex) when (ex.NativeErrorCode == 1223) // ERROR_CANCELLED (user clicked No on UAC)
        {
            return false;
        }
        catch
        {
            return false;
        }
    }
}
