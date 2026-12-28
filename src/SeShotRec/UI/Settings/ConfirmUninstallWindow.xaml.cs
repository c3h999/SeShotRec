using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using SeShotRec.Platform;

namespace SeShotRec.UI.Settings;

public partial class ConfirmUninstallWindow : Window
{
    public bool RemoveUserSettings => DeleteSettingsCheck.IsChecked == true;

    public ConfirmUninstallWindow()
    {
        InitializeComponent();
        SourceInitialized += (_, _) => ApplyDarkTitleBar();
    }

    private void ApplyDarkTitleBar()
    {
        try
        {
            IntPtr hwnd = new WindowInteropHelper(this).Handle;
            if (hwnd == IntPtr.Zero) return;

            int useDark = 1;
            Win32Native.DwmSetWindowAttribute(hwnd, Win32Native.DWMWA_USE_IMMERSIVE_DARK_MODE, ref useDark, Marshal.SizeOf<int>());

            int captionColor = 0x00181514; // #141518 BGR
            Win32Native.DwmSetWindowAttribute(hwnd, Win32Native.DWMWA_CAPTION_COLOR, ref captionColor, Marshal.SizeOf<int>());
        }
        catch { }
    }

    private void Confirm_Click(object sender, RoutedEventArgs e)
    {
        DialogResult = true;
        Close();
    }

    private void Cancel_Click(object sender, RoutedEventArgs e)
    {
        DialogResult = false;
        Close();
    }
}
