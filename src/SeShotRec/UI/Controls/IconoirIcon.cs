using System.Collections.Concurrent;
using System.Globalization;
using System.Windows;
using System.Windows.Documents;
using System.Windows.Media;

namespace SeShotRec.UI.Controls;

/// <summary>
/// Renders official Iconoir 24x24 vector stroke icons crisply at any DPI,
/// automatically inheriting Foreground from parent controls and applying
/// subtle optical alignment where geometry requires it.
/// </summary>
public sealed class IconoirIcon : FrameworkElement
{
    private static readonly ConcurrentDictionary<string, Geometry> ParsedGeometryCache = new();

    public static readonly DependencyProperty KindProperty =
        DependencyProperty.Register(
            nameof(Kind),
            typeof(string),
            typeof(IconoirIcon),
            new FrameworkPropertyMetadata(string.Empty, FrameworkPropertyMetadataOptions.AffectsRender));

    public static readonly DependencyProperty SizeProperty =
        DependencyProperty.Register(
            nameof(Size),
            typeof(double),
            typeof(IconoirIcon),
            new FrameworkPropertyMetadata(16.0, FrameworkPropertyMetadataOptions.AffectsMeasure | FrameworkPropertyMetadataOptions.AffectsRender));

    public static readonly DependencyProperty StrokeThicknessProperty =
        DependencyProperty.Register(
            nameof(StrokeThickness),
            typeof(double),
            typeof(IconoirIcon),
            new FrameworkPropertyMetadata(1.65, FrameworkPropertyMetadataOptions.AffectsRender));

    public static readonly DependencyProperty IsFilledProperty =
        DependencyProperty.Register(
            nameof(IsFilled),
            typeof(bool),
            typeof(IconoirIcon),
            new FrameworkPropertyMetadata(false, FrameworkPropertyMetadataOptions.AffectsRender));

    public static readonly DependencyProperty OpticalOffsetXProperty =
        DependencyProperty.Register(
            nameof(OpticalOffsetX),
            typeof(double),
            typeof(IconoirIcon),
            new FrameworkPropertyMetadata(0.0, FrameworkPropertyMetadataOptions.AffectsRender));

    public static readonly DependencyProperty OpticalOffsetYProperty =
        DependencyProperty.Register(
            nameof(OpticalOffsetY),
            typeof(double),
            typeof(IconoirIcon),
            new FrameworkPropertyMetadata(0.0, FrameworkPropertyMetadataOptions.AffectsRender));

    public static readonly DependencyProperty ForegroundProperty =
        TextElement.ForegroundProperty.AddOwner(
            typeof(IconoirIcon),
            new FrameworkPropertyMetadata(Brushes.White, FrameworkPropertyMetadataOptions.AffectsRender | FrameworkPropertyMetadataOptions.Inherits));

    public string Kind
    {
        get => (string)GetValue(KindProperty);
        set => SetValue(KindProperty, value);
    }

    public double Size
    {
        get => (double)GetValue(SizeProperty);
        set => SetValue(SizeProperty, value);
    }

    public double StrokeThickness
    {
        get => (double)GetValue(StrokeThicknessProperty);
        set => SetValue(StrokeThicknessProperty, value);
    }

    public bool IsFilled
    {
        get => (bool)GetValue(IsFilledProperty);
        set => SetValue(IsFilledProperty, value);
    }

    public double OpticalOffsetX
    {
        get => (double)GetValue(OpticalOffsetXProperty);
        set => SetValue(OpticalOffsetXProperty, value);
    }

    public double OpticalOffsetY
    {
        get => (double)GetValue(OpticalOffsetYProperty);
        set => SetValue(OpticalOffsetYProperty, value);
    }

    public Brush Foreground
    {
        get => (Brush)GetValue(ForegroundProperty);
        set => SetValue(ForegroundProperty, value);
    }

    private Pen? _cachedPen;
    private Brush? _cachedPenBrush;
    private double _cachedPenThickness;

    public IconoirIcon()
    {
        IsHitTestVisible = false;
        SnapsToDevicePixels = false;
        UseLayoutRounding = true;
        VerticalAlignment = VerticalAlignment.Center;
        HorizontalAlignment = HorizontalAlignment.Center;
    }

    protected override Size MeasureOverride(Size availableSize) => new(Size, Size);

    protected override void OnRender(DrawingContext dc)
    {
        if (string.IsNullOrWhiteSpace(Kind)) return;
        if (!IconoirIconData.Icons.TryGetValue(Kind, out IconoirPrimitive[]? primitives)) return;

        Brush fg = Foreground ?? Brushes.White;
        Pen pen = GetOrCreatePen(fg, StrokeThickness);

        // Optical centering: nudge asymmetric play triangle slightly toward its point.
        double autoOffsetX = OpticalOffsetX == 0 && Kind.Equals("play", StringComparison.OrdinalIgnoreCase)
            ? 0.5
            : OpticalOffsetX;

        double offsetX = Math.Max(0, (ActualWidth - Size) * 0.5) + autoOffsetX;
        double offsetY = Math.Max(0, (ActualHeight - Size) * 0.5) + OpticalOffsetY;
        double scale = Size / 24.0;

        dc.PushTransform(new TranslateTransform(offsetX, offsetY));
        dc.PushTransform(new ScaleTransform(scale, scale));
        try
        {
            foreach (IconoirPrimitive prim in primitives)
            {
                Brush? fill = (IsFilled || prim.FillCurrentColor) ? fg : null;
                switch (prim)
                {
                    case IconoirPath p:
                        dc.DrawGeometry(fill, pen, GetParsedGeometry(p.Data));
                        break;

                    case IconoirLine l:
                        dc.DrawLine(pen, new Point(l.X1, l.Y1), new Point(l.X2, l.Y2));
                        break;

                    case IconoirRect r:
                        dc.DrawRoundedRectangle(fill, pen, new Rect(r.X, r.Y, r.W, r.H), r.Rx, r.Ry);
                        break;

                    case IconoirCircle c:
                        dc.DrawEllipse(fill, pen, new Point(c.Cx, c.Cy), c.R, c.R);
                        break;

                    case IconoirPoly poly:
                        dc.DrawGeometry(fill, pen, ParsePoly(poly.Points, poly.Closed));
                        break;
                }
            }
        }
        finally
        {
            dc.Pop();
            dc.Pop();
        }
    }

    private Pen GetOrCreatePen(Brush brush, double thickness)
    {
        if (_cachedPen is not null && ReferenceEquals(_cachedPenBrush, brush) && _cachedPenThickness == thickness)
            return _cachedPen;

        var pen = new Pen(brush, thickness)
        {
            StartLineCap = PenLineCap.Round,
            EndLineCap = PenLineCap.Round,
            LineJoin = PenLineJoin.Round
        };
        if (pen.CanFreeze) pen.Freeze();
        _cachedPen = pen;
        _cachedPenBrush = brush;
        _cachedPenThickness = thickness;
        return pen;
    }

    private static Geometry GetParsedGeometry(string pathData)
    {
        return ParsedGeometryCache.GetOrAdd(pathData, static data =>
        {
            Geometry g = Geometry.Parse(data);
            if (g.CanFreeze) g.Freeze();
            return g;
        });
    }

    private static Geometry ParsePoly(string pointsText, bool closed)
    {
        string key = (closed ? "PG:" : "PL:") + pointsText;
        return ParsedGeometryCache.GetOrAdd(key, _ =>
        {
            string[] tokens = pointsText.Split([' ', ','], StringSplitOptions.RemoveEmptyEntries);
            var geo = new StreamGeometry();
            using (StreamGeometryContext ctx = geo.Open())
            {
                for (int i = 0; i + 1 < tokens.Length; i += 2)
                {
                    double x = double.Parse(tokens[i], CultureInfo.InvariantCulture);
                    double y = double.Parse(tokens[i + 1], CultureInfo.InvariantCulture);
                    var pt = new Point(x, y);
                    if (i == 0) ctx.BeginFigure(pt, isFilled: closed, isClosed: closed);
                    else ctx.LineTo(pt, isStroked: true, isSmoothJoin: true);
                }
            }
            geo.Freeze();
            return geo;
        });
    }
}
