using System.Windows;
using System.Windows.Media;

namespace SeShotRec.UI.Controls;

/// <summary>
/// Draws an outer ring and inner color fill from the exact same floating-point center
/// so layout rounding can never shift the inner dot off-center at any DPI.
/// </summary>
public sealed class ColorSwatchIcon : FrameworkElement
{
    private static readonly SolidColorBrush DefaultFill = CreateFrozenBrush(Color.FromRgb(0xE0, 0x5A, 0x68));
    private static readonly SolidColorBrush DefaultRing = CreateFrozenBrush(Color.FromArgb(0x99, 0xFF, 0xFF, 0xFF));

    private Pen? _cachedRingPen;
    private Brush? _cachedRingBrush;

    public static readonly DependencyProperty FillProperty =
        DependencyProperty.Register(
            nameof(Fill),
            typeof(Brush),
            typeof(ColorSwatchIcon),
            new FrameworkPropertyMetadata(DefaultFill, FrameworkPropertyMetadataOptions.AffectsRender));

    public static readonly DependencyProperty RingBrushProperty =
        DependencyProperty.Register(
            nameof(RingBrush),
            typeof(Brush),
            typeof(ColorSwatchIcon),
            new FrameworkPropertyMetadata(DefaultRing, FrameworkPropertyMetadataOptions.AffectsRender));

    public static readonly DependencyProperty SizeProperty =
        DependencyProperty.Register(
            nameof(Size),
            typeof(double),
            typeof(ColorSwatchIcon),
            new FrameworkPropertyMetadata(15.0, FrameworkPropertyMetadataOptions.AffectsMeasure | FrameworkPropertyMetadataOptions.AffectsRender));

    public Brush Fill
    {
        get => (Brush)GetValue(FillProperty);
        set => SetValue(FillProperty, value);
    }

    public Brush RingBrush
    {
        get => (Brush)GetValue(RingBrushProperty);
        set => SetValue(RingBrushProperty, value);
    }

    public double Size
    {
        get => (double)GetValue(SizeProperty);
        set => SetValue(SizeProperty, value);
    }

    public ColorSwatchIcon()
    {
        IsHitTestVisible = false;
        SnapsToDevicePixels = false;
        UseLayoutRounding = false;
        VerticalAlignment = VerticalAlignment.Center;
        HorizontalAlignment = HorizontalAlignment.Center;
    }

    protected override Size MeasureOverride(Size availableSize) => new(Size, Size);

    protected override void OnRender(DrawingContext dc)
    {
        double w = ActualWidth > 0 ? ActualWidth : Size;
        double h = ActualHeight > 0 ? ActualHeight : Size;
        var center = new Point(w * 0.5, h * 0.5);

        double outerRadius = Size * 0.42;
        double innerRadius = Size * 0.28;

        Brush ringBrush = RingBrush ?? DefaultRing;
        if (_cachedRingPen is null || !ReferenceEquals(_cachedRingBrush, ringBrush))
        {
            var pen = new Pen(ringBrush, 1.25);
            if (pen.CanFreeze) pen.Freeze();
            _cachedRingPen = pen;
            _cachedRingBrush = ringBrush;
        }

        dc.DrawEllipse(null, _cachedRingPen, center, outerRadius, outerRadius);
        dc.DrawEllipse(Fill ?? DefaultFill, null, center, innerRadius, innerRadius);
    }

    private static SolidColorBrush CreateFrozenBrush(Color c)
    {
        var b = new SolidColorBrush(c);
        b.Freeze();
        return b;
    }
}
