using System.Diagnostics;
using System.Windows;
using SeShotRec.Core;
using SeShotRec.Core.Services;
using SeShotRec.UI.Settings;

namespace SeShotRec;

public partial class App : Application
{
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

        _singleInstanceMutex = new Mutex(initiallyOwned: true, "Local\\SeShotRec_SingleInstance_V1", out bool createdNew);
        if (!createdNew)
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
