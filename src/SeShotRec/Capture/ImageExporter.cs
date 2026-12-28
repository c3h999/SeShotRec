using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Windows;
using System.Windows.Media.Imaging;
using SeShotRec.Capture.Annotations;
using SeShotRec.Core.Models;
using DColor = System.Drawing.Color;
using DPen = System.Drawing.Pen;
using DPointF = System.Drawing.PointF;
using DRect = System.Drawing.Rectangle;
using DSolidBrush = System.Drawing.SolidBrush;

namespace SeShotRec.Capture;

/// <summary>
/// Composites the cropped physical-pixel screenshot with all vector annotations
/// (scaling coordinates smoothly from WPF overlay DIPs into exact physical pixels).
/// </summary>
public static class ImageExporter
{
    public static Bitmap RenderAnnotatedRegion(
        CapturedScreen screen,
        CaptureRegion regionPx,
        Rect selectionDip,
        IReadOnlyList<AnnotationItem> annotations)
    {
        int srcX = Math.Clamp(regionPx.X - screen.VirtualBoundsPx.X, 0, screen.RawBitmap.Width - 1);
        int srcY = Math.Clamp(regionPx.Y - screen.VirtualBoundsPx.Y, 0, screen.RawBitmap.Height - 1);
        int w = Math.Clamp(regionPx.Width, 1, screen.RawBitmap.Width - srcX);
        int h = Math.Clamp(regionPx.Height, 1, screen.RawBitmap.Height - srcY);

        var result = new Bitmap(w, h, PixelFormat.Format32bppPArgb);
        using (Graphics g = CreateHighQualityGraphics(result))
        {
            g.DrawImage(
                screen.RawBitmap,
                new DRect(0, 0, w, h),
                new DRect(srcX, srcY, w, h),
                GraphicsUnit.Pixel);
        }

        double scaleX = selectionDip.Width > 0 ? w / selectionDip.Width : 1.0;
        double scaleY = selectionDip.Height > 0 ? h / selectionDip.Height : 1.0;
        double scaleAvg = (scaleX + scaleY) * 0.5;

        DPointF ToLocal(System.Windows.Point pt) => new(
            (float)((pt.X - selectionDip.Left) * scaleX),
            (float)((pt.Y - selectionDip.Top) * scaleY));

        Graphics? activeGraphics = null;
        try
        {
            foreach (AnnotationItem item in annotations)
            {
                if (item.Tool == AnnotationTool.Blur)
                {
                    activeGraphics?.Dispose();
                    activeGraphics = null;
                    ApplyPixelate(result, item, selectionDip, scaleX, scaleY);
                    continue;
                }

                activeGraphics ??= CreateHighQualityGraphics(result);

                switch (item.Tool)
                {
                    case AnnotationTool.Pen:
                        DrawFreehand(activeGraphics, item, ToLocal, scaleAvg);
                        break;

                    case AnnotationTool.Line:
                        DrawLine(activeGraphics, item, ToLocal, scaleAvg);
                        break;

                    case AnnotationTool.Arrow:
                        DrawArrow(activeGraphics, item, ToLocal, scaleAvg);
                        break;
                }
            }
        }
        finally
        {
            activeGraphics?.Dispose();
        }

        return result;
    }

    private static Graphics CreateHighQualityGraphics(Bitmap bitmap)
    {
        var g = Graphics.FromImage(bitmap);
        g.SmoothingMode = SmoothingMode.AntiAlias;
        g.InterpolationMode = InterpolationMode.HighQualityBicubic;
        g.PixelOffsetMode = PixelOffsetMode.HighQuality;
        return g;
    }

    public static BitmapSource RenderToBitmapSource(
        CapturedScreen screen,
        CaptureRegion regionPx,
        Rect selectionDip,
        IReadOnlyList<AnnotationItem> annotations)
    {
        using Bitmap bmp = RenderAnnotatedRegion(screen, regionPx, selectionDip, annotations);
        return ScreenCaptureService.ConvertBitmapToBitmapSource(bmp);
    }

    public static void SaveToFile(Bitmap bitmap, string filePath)
    {
        string? dir = Path.GetDirectoryName(filePath);
        if (!string.IsNullOrEmpty(dir))
        {
            Directory.CreateDirectory(dir);
        }

        string ext = Path.GetExtension(filePath).ToLowerInvariant();
        if (ext is ".jpg" or ".jpeg")
        {
            ImageCodecInfo? jpegCodec = ImageCodecInfo.GetImageEncoders()
                .FirstOrDefault(c => c.FormatID == ImageFormat.Jpeg.Guid);
            if (jpegCodec is not null)
            {
                using var encParams = new EncoderParameters(1);
                encParams.Param[0] = new EncoderParameter(Encoder.Quality, 95L);
                bitmap.Save(filePath, jpegCodec, encParams);
                return;
            }
            bitmap.Save(filePath, ImageFormat.Jpeg);
        }
        else
        {
            bitmap.Save(filePath, ImageFormat.Png);
        }
    }

    private static DColor ToDrawingColor(System.Windows.Media.Color c) =>
        DColor.FromArgb(c.A, c.R, c.G, c.B);

    private static void DrawFreehand(
        Graphics g,
        AnnotationItem item,
        Func<System.Windows.Point, DPointF> toLocal,
        double scale)
    {
        if (item.Points.Count < 2) return;
        var pts = new DPointF[item.Points.Count];
        for (int i = 0; i < item.Points.Count; i++)
        {
            pts[i] = toLocal(item.Points[i]);
        }

        float width = (float)Math.Max(1.0, item.Thickness * scale);
        using var pen = new DPen(ToDrawingColor(item.Color), width)
        {
            StartCap = LineCap.Round,
            EndCap = LineCap.Round,
            LineJoin = LineJoin.Round
        };
        g.DrawLines(pen, pts);
    }

    private static void DrawLine(
        Graphics g,
        AnnotationItem item,
        Func<System.Windows.Point, DPointF> toLocal,
        double scale)
    {
        DPointF p1 = toLocal(item.Start);
        DPointF p2 = toLocal(item.End);
        float width = (float)Math.Max(1.0, item.Thickness * scale);
        using var pen = new DPen(ToDrawingColor(item.Color), width)
        {
            StartCap = LineCap.Round,
            EndCap = LineCap.Round
        };
        g.DrawLine(pen, p1, p2);
    }

    private static void DrawArrow(
        Graphics g,
        AnnotationItem item,
        Func<System.Windows.Point, DPointF> toLocal,
        double scale)
    {
        DPointF p1 = toLocal(item.Start);
        DPointF p2 = toLocal(item.End);
        float width = (float)Math.Max(1.0, item.Thickness * scale);

        if (!ArrowGeometryHelper.TryCompute(p1.X, p1.Y, p2.X, p2.Y, width, 12.0 * scale, out ArrowGeometry arrow))
            return;

        using var pen = new DPen(ToDrawingColor(item.Color), width)
        {
            StartCap = LineCap.Round,
            EndCap = LineCap.Flat
        };
        g.DrawLine(pen, p1, new DPointF((float)arrow.ShaftEndX, (float)arrow.ShaftEndY));

        using var brush = new DSolidBrush(ToDrawingColor(item.Color));
        g.FillPolygon(brush,
        [
            p2,
            new DPointF((float)arrow.LeftWingX, (float)arrow.LeftWingY),
            new DPointF((float)arrow.RightWingX, (float)arrow.RightWingY)
        ]);
    }

    private static void ApplyPixelate(
        Bitmap target,
        AnnotationItem item,
        Rect selectionDip,
        double scaleX,
        double scaleY)
    {
        Rect b = item.Bounds;
        int x = (int)Math.Floor((b.Left - selectionDip.Left) * scaleX);
        int y = (int)Math.Floor((b.Top - selectionDip.Top) * scaleY);
        int w = (int)Math.Ceiling(b.Width * scaleX);
        int h = (int)Math.Ceiling(b.Height * scaleY);

        int x0 = Math.Clamp(x, 0, target.Width);
        int y0 = Math.Clamp(y, 0, target.Height);
        int x1 = Math.Clamp(x + w, 0, target.Width);
        int y1 = Math.Clamp(y + h, 0, target.Height);

        int rw = x1 - x0;
        int rh = y1 - y0;
        if (rw < 2 || rh < 2) return;

        int blockSize = Math.Max(8, (int)Math.Round(12 * ((scaleX + scaleY) * 0.5)));

        BitmapData data = target.LockBits(
            new DRect(x0, y0, rw, rh),
            ImageLockMode.ReadWrite,
            PixelFormat.Format32bppPArgb);
        try
        {
            unsafe
            {
                byte* scan0 = (byte*)data.Scan0;
                int stride = data.Stride;

                for (int by = 0; by < rh; by += blockSize)
                {
                    int bh = Math.Min(blockSize, rh - by);
                    for (int bx = 0; bx < rw; bx += blockSize)
                    {
                        int bw = Math.Min(blockSize, rw - bx);
                        long sumB = 0, sumG = 0, sumR = 0;
                        int count = bw * bh;

                        for (int py = by; py < by + bh; py++)
                        {
                            byte* row = scan0 + py * stride;
                            for (int px = bx; px < bx + bw; px++)
                            {
                                int idx = px * 4;
                                sumB += row[idx];
                                sumG += row[idx + 1];
                                sumR += row[idx + 2];
                            }
                        }

                        byte avgB = (byte)(sumB / count);
                        byte avgG = (byte)(sumG / count);
                        byte avgR = (byte)(sumR / count);

                        for (int py = by; py < by + bh; py++)
                        {
                            byte* row = scan0 + py * stride;
                            for (int px = bx; px < bx + bw; px++)
                            {
                                int idx = px * 4;
                                row[idx] = avgB;
                                row[idx + 1] = avgG;
                                row[idx + 2] = avgR;
                                row[idx + 3] = 255;
                            }
                        }
                    }
                }
            }
        }
        finally
        {
            target.UnlockBits(data);
        }
    }
}
