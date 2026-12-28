using System.Runtime.InteropServices;
using SeShotRec.Core.Models;

namespace SeShotRec.Platform;

public sealed class DisplayService
{
    public CaptureRegion GetVirtualScreenBounds()
    {
        int x = Win32Native.GetSystemMetrics(Win32Native.SM_XVIRTUALSCREEN);
        int y = Win32Native.GetSystemMetrics(Win32Native.SM_YVIRTUALSCREEN);
        int w = Win32Native.GetSystemMetrics(Win32Native.SM_CXVIRTUALSCREEN);
        int h = Win32Native.GetSystemMetrics(Win32Native.SM_CYVIRTUALSCREEN);
        return new CaptureRegion(x, y, w, h);
    }

    public CaptureRegion GetCurrentMonitorBounds()
    {
        Win32Native.GetCursorPos(out var pt);
        return GetMonitorBoundsAt(pt.X, pt.Y);
    }

    public CaptureRegion GetCurrentMonitorWorkArea()
    {
        Win32Native.GetCursorPos(out var pt);
        return GetMonitorWorkAreaAt(pt.X, pt.Y);
    }

    public CaptureRegion GetMonitorBoundsAt(int px, int py)
    {
        if (TryGetMonitorInfoAt(px, py, out var info))
        {
            return new CaptureRegion(
                info.rcMonitor.Left,
                info.rcMonitor.Top,
                info.rcMonitor.Width,
                info.rcMonitor.Height);
        }
        return GetVirtualScreenBounds();
    }

    public CaptureRegion GetMonitorWorkAreaAt(int px, int py)
    {
        if (TryGetMonitorInfoAt(px, py, out var info))
        {
            return new CaptureRegion(
                info.rcWork.Left,
                info.rcWork.Top,
                info.rcWork.Width,
                info.rcWork.Height);
        }
        return GetVirtualScreenBounds();
    }

    private static bool TryGetMonitorInfoAt(int px, int py, out Win32Native.MONITORINFO info)
    {
        info = new Win32Native.MONITORINFO
        {
            cbSize = Marshal.SizeOf<Win32Native.MONITORINFO>()
        };
        var pt = new Win32Native.POINT { X = px, Y = py };
        IntPtr hMon = Win32Native.MonitorFromPoint(pt, Win32Native.MONITOR_DEFAULTTONEAREST);
        return hMon != IntPtr.Zero && Win32Native.GetMonitorInfo(hMon, ref info);
    }

    public IReadOnlyList<CaptureRegion> GetAllMonitorBounds()
    {
        var list = new List<CaptureRegion>();
        Win32Native.EnumDisplayMonitors(IntPtr.Zero, IntPtr.Zero,
            (IntPtr hMon, IntPtr hdc, ref Win32Native.RECT rect, IntPtr data) =>
            {
                list.Add(new CaptureRegion(rect.Left, rect.Top, rect.Width, rect.Height));
                return true;
            },
            IntPtr.Zero);

        if (list.Count == 0)
        {
            list.Add(GetVirtualScreenBounds());
        }
        return list;
    }
}
