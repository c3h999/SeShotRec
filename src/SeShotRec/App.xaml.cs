using System.Diagnostics;
using System.Windows;
using SeShotRec.Core;
using SeShotRec.Core.Services;
using SeShotRec.Platform;
using SeShotRec.UI.Settings;

namespace SeShotRec;

public partial class App : Application
{
    private const string SingleInstanceMutexName = "Local\\SeShotRec_SingleInstance_V1";
    private Mutex? _singleInstanceMutex;
    private AppController? _controller;

    protected override void OnStartup(StartupEventArgs e)
    {
        base.OnStartup(e);

        if (e.Args.Any(a => string.Equals(a, "--uninstall", StringComparison.OrdinalIgnoreCase)))
        {
            RunUninstallMode();
            Shutdown();
            return;
        }

        bool isElevatedRestart = e.Args.Any(a => string.Equals(a, ElevationHelper.ElevatedRestartArg, StringComparison.OrdinalIgnoreCase));

        // If user enabled "Run as Administrator", trigger standard UAC elevation before acquiring tray/hotkeys
        if (!isElevatedRestart && !ElevationHelper.IsRunningAsAdministrator())
        {
            var precheckSettings = new SettingsService();
            if (precheckSettings.Current.RunAsAdministrator && ElevationHelper.TryRestartAsAdministrator())
            {
                Shutdown();
                return;
            }
        }

        if (!TryAcquireSingleInstanceMutex(waitForPreviousExit: isElevatedRestart))
        {
            MessageBox.Show(
                "SeShotRec уже запущен и работает в системном трее (рядом с часами).",
                "SeShotRec",
                MessageBoxButton.OK,
                MessageBoxImage.Information);
            Shutdown();
            return;
        }

        DispatcherUnhandledException += (_, args) =>
        {
            MessageBox.Show(
                $"Непредвиденная ошибка:\n{args.Exception.Message}",
                "SeShotRec",
                MessageBoxButton.OK,
                MessageBoxImage.Error);
            args.Handled = true;
        };

        _controller = new AppController();
    }

    private bool TryAcquireSingleInstanceMutex(bool waitForPreviousExit)
    {
        int attempts = waitForPreviousExit ? 30 : 1;
        for (int i = 0; i < attempts; i++)
        {
            var mutex = new Mutex(initiallyOwned: true, SingleInstanceMutexName, out bool createdNew);
            if (createdNew)
            {
                _singleInstanceMutex = mutex;
                return true;
            }

            mutex.Dispose();
            if (i + 1 < attempts)
            {
                Thread.Sleep(100);
            }
        }
        return false;
    }

    private static void RunUninstallMode()
    {
        var confirm = new ConfirmUninstallWindow();
        if (confirm.ShowDialog() != true)
            return;

        // Close any other running SeShotRec instances before deleting installed files
        int currentPid = Environment.ProcessId;
        foreach (Process proc in Process.GetProcessesByName("SeShotRec"))
        {
            using (proc)
            {
                if (proc.Id == currentPid) continue;
                try { proc.Kill(entireProcessTree: true); proc.WaitForExit(3000); } catch { }
            }
        }

        UninstallerService.PerformUninstall(confirm.RemoveUserSettings);
    }

    protected override void OnExit(ExitEventArgs e)
    {
        _controller?.Dispose();
        _singleInstanceMutex?.Dispose();
        base.OnExit(e);
    }
}
