using System.Windows;
using System.Windows.Media;
using SeShotRec.Core.Models;
using SeShotRec.Platform;

namespace SeShotRec.UI.Recording;

public partial class RecordingFrameWindow : Window
{
    private const int BorderPx = 3;
    private static readonly SolidColorBrush RecordingBrush = CreateFrozenBrush(Color.FromRgb(0xD9, 0x4E, 0x5D));
    private static readonly SolidColorBrush PausedBrush = CreateFrozenBrush(Color.FromRgb(0xD9, 0x9B, 0x38));

    private readonly CaptureRegion _frameBoundsPx;

    public RecordingFrameWindow(CaptureRegion recordingRegionPx)
    {
        InitializeComponent();

        // Expand slightly outward so the frame sits outside the captured pixels
        _frameBoundsPx = new CaptureRegion(
            recordingRegionPx.X - BorderPx,
            recordingRegionPx.Y - BorderPx,
            recordingRegionPx.Width + BorderPx * 2,
            recordingRegionPx.Height + BorderPx * 2);

        SourceInitialized += (_, _) =>
        {
            WindowExclusionHelper.MakeClickThrough(this);
            WindowExclusionHelper.SetExcludedFromCapture(this, true);
            WindowExclusionHelper.SetPhysicalBounds(this, _frameBoundsPx, activate: false);
        };
    }

    public void SetPaused(bool paused)
    {
        FrameBorder.BorderBrush = paused ? PausedBrush : RecordingBrush;
    }

    private static SolidColorBrush CreateFrozenBrush(Color c)
    {
        var b = new SolidColorBrush(c);
        b.Freeze();
        return b;
    }
}
