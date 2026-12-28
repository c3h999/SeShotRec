namespace SeShotRec.Core.Models;

/// <summary>
/// Represents a screen region in physical screen pixels (matching Win32 VirtualScreen coordinates).
/// </summary>
public readonly record struct CaptureRegion(int X, int Y, int Width, int Height)
{
    public bool IsEmpty => Width <= 0 || Height <= 0;

    public int Right => X + Width;
    public int Bottom => Y + Height;

    /// <summary>
    /// Aligns width and height to even numbers (>= 2) required by H.264 (yuv420p),
    /// clamping inside the given virtual desktop bounds.
    /// </summary>
    public CaptureRegion ToEvenVideoRegion(CaptureRegion bounds)
    {
        int left = Math.Clamp(X, bounds.X, bounds.Right - 2);
        int top = Math.Clamp(Y, bounds.Y, bounds.Bottom - 2);
        int maxW = bounds.Right - left;
        int maxH = bounds.Bottom - top;

        int w = Math.Clamp(Width, 2, maxW);
        int h = Math.Clamp(Height, 2, maxH);

        // Make even (required by yuv420p / H.264)
        w &= ~1;
        h &= ~1;

        if (w < 2) w = 2;
        if (h < 2) h = 2;

        return new CaptureRegion(left, top, w, h);
    }

    public override string ToString() => $"{Width} × {Height}";
}
