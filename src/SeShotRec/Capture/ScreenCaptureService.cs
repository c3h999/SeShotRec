using System.Drawing;
using System.Drawing.Imaging;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media.Imaging;
using SeShotRec.Core.Models;
using SeShotRec.Platform;

namespace SeShotRec.Capture;

public sealed class CapturedScreen : IDisposable
{
    public CaptureRegion VirtualBoundsPx { get; }
    public Bitmap RawBitmap { get; }
    public BitmapSource DisplaySource { get; }

    public CapturedScreen(CaptureRegion virtualBoundsPx, Bitmap rawBitmap, BitmapSource displaySource)
    {
        VirtualBoundsPx = virtualBoundsPx;
        RawBitmap = rawBitmap;
        DisplaySource = displaySource;
    }

    public void Dispose()
    {
        RawBitmap.Dispose();
    }
}

public sealed class ScreenCaptureService
{
    private readonly DisplayService _displayService;

    public ScreenCaptureService(DisplayService displayService)
    {
        _displayService = displayService;
    }

    public CapturedScreen CaptureVirtualScreen()
    {
        CaptureRegion bounds = _displayService.GetVirtualScreenBounds();
        if (bounds.Width <= 0 || bounds.Height <= 0)
        {
            throw new InvalidOperationException("Экран недоступен для захвата (нулевые размеры рабочего стола).");
        }

        IntPtr screenDc = Win32Native.GetDC(IntPtr.Zero);
        if (screenDc == IntPtr.Zero)
        {
            throw new InvalidOperationException("Не удалось получить контекст экрана (GetDC).");
        }

        var bmp = new Bitmap(bounds.Width, bounds.Height, PixelFormat.Format32bppPArgb);
        try
        {
            try
            {
                using Graphics g = Graphics.FromImage(bmp);
                IntPtr destDc = g.GetHdc();
                try
                {
                    if (!Win32Native.BitBlt(
                        destDc,
                        0, 0,
                        bounds.Width, bounds.Height,
                        screenDc,
                        bounds.X, bounds.Y,
                        Win32Native.SRCCOPY | Win32Native.CAPTUREBLT))
                    {
                        throw new InvalidOperationException("Не удалось скопировать изображение экрана (BitBlt).");
                    }
                }
                finally
                {
                    g.ReleaseHdc(destDc);
                }
            }
            finally
            {
                Win32Native.ReleaseDC(IntPtr.Zero, screenDc);
            }

            BitmapSource source = ConvertBitmapToBitmapSource(bmp);
            return new CapturedScreen(bounds, bmp, source);
        }
        catch
        {
            bmp.Dispose();
            throw;
        }
    }

    public static BitmapSource ConvertBitmapToBitmapSource(Bitmap bitmap)
    {
        IntPtr hBitmap = bitmap.GetHbitmap();
        try
        {
            BitmapSource src = Imaging.CreateBitmapSourceFromHBitmap(
                hBitmap,
                IntPtr.Zero,
                Int32Rect.Empty,
                BitmapSizeOptions.FromEmptyOptions());
            src.Freeze();
            return src;
        }
        finally
        {
            Win32Native.DeleteObject(hBitmap);
        }
    }
}
