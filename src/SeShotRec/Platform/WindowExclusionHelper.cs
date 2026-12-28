using System.Windows;
using System.Windows.Interop;
using SeShotRec.Core.Models;

namespace SeShotRec.Platform;

public static class WindowExclusionHelper
{
    public static bool SetExcludedFromCapture(Window window, bool exclude = true)
    {
        IntPtr hwnd = new WindowInteropHelper(window).Handle;
        if (hwnd == IntPtr.Zero) return false;
        return Win32Native.SetWindowDisplayAffinity(
            hwnd,
            exclude ? Win32Native.WDA_EXCLUDEFROMCAPTURE : Win32Native.WDA_NONE);
    }

    public static void MakeClickThrough(Window window)
    {
        IntPtr hwnd = new WindowInteropHelper(window).Handle;
        if (hwnd == IntPtr.Zero) return;

        long exStyle = Win32Native.GetWindowLongPtr(hwnd, Win32Native.GWL_EXSTYLE).ToInt64();
        exStyle |= Win32Native.WS_EX_TRANSPARENT
                 | Win32Native.WS_EX_LAYERED
                 | Win32Native.WS_EX_TOOLWINDOW
                 | Win32Native.WS_EX_NOACTIVATE;

        Win32Native.SetWindowLongPtr(hwnd, Win32Native.GWL_EXSTYLE, new IntPtr(exStyle));
        Win32Native.SetWindowPos(
            hwnd,
            Win32Native.HWND_TOPMOST,
            0, 0, 0, 0,
            Win32Native.SWP_NOMOVE | Win32Native.SWP_NOSIZE | Win32Native.SWP_NOACTIVATE | Win32Native.SWP_FRAMECHANGED);
    }

    public static void HideFromAltTab(Window window)
    {
        IntPtr hwnd = new WindowInteropHelper(window).Handle;
        if (hwnd == IntPtr.Zero) return;

        long exStyle = Win32Native.GetWindowLongPtr(hwnd, Win32Native.GWL_EXSTYLE).ToInt64();
        exStyle |= Win32Native.WS_EX_TOOLWINDOW;
        Win32Native.SetWindowLongPtr(hwnd, Win32Native.GWL_EXSTYLE, new IntPtr(exStyle));
    }

    public static void SetPhysicalBounds(Window window, CaptureRegion boundsPx, bool activate = false)
    {
        IntPtr hwnd = new WindowInteropHelper(window).Handle;
        if (hwnd == IntPtr.Zero) return;

        uint flags = Win32Native.SWP_SHOWWINDOW | (activate ? 0u : Win32Native.SWP_NOACTIVATE);
        Win32Native.SetWindowPos(
            hwnd,
            Win32Native.HWND_TOPMOST,
            boundsPx.X,
            boundsPx.Y,
            boundsPx.Width,
            boundsPx.Height,
            flags);
    }

    public static void SetPhysicalPosition(Window window, int xPx, int yPx)
    {
        IntPtr hwnd = new WindowInteropHelper(window).Handle;
        if (hwnd == IntPtr.Zero) return;

        Win32Native.SetWindowPos(
            hwnd,
            Win32Native.HWND_TOPMOST,
            xPx,
            yPx,
            0,
            0,
            Win32Native.SWP_NOSIZE | Win32Native.SWP_NOACTIVATE);
    }
}
