using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using SeShotRec.Capture.Annotations;

namespace SeShotRec.UI.Overlay;

public sealed class AnnotationCanvas : FrameworkElement
{
    private sealed record CachedStroke(Brush Brush, Pen Pen, Geometry? PrimaryGeometry, Geometry? SecondaryGeometry);

    private static readonly SolidColorBrush BlurDraftFill = CreateFrozenBrush(Color.FromArgb(120, 40, 45, 58));
    private static readonly Pen BlurDraftPen = CreateFrozenDashPen(Color.FromArgb(220, 255, 255, 255), 1.2);

    private readonly Dictionary<AnnotationItem, BitmapSource> _blurCache = new();
    private readonly Dictionary<AnnotationItem, CachedStroke> _strokeCache = new();
    private IReadOnlyList<AnnotationItem> _items = [];
    private AnnotationItem? _activeItem;

    public Func<Rect, BitmapSource?>? BlurPreviewFactory { get; set; }

    public void UpdateAnnotations(IReadOnlyList<AnnotationItem> items, AnnotationItem? activeItem)
    {
        _items = items;
        _activeItem = activeItem;

        // Prune caches for undone items
        if (_blurCache.Count > 0 || _strokeCache.Count > 0)
        {
            var alive = new HashSet<AnnotationItem>(items);
            foreach (AnnotationItem key in _blurCache.Keys.ToList())
            {
                if (!alive.Contains(key)) _blurCache.Remove(key);
            }
            foreach (AnnotationItem key in _strokeCache.Keys.ToList())
            {
                if (!alive.Contains(key)) _strokeCache.Remove(key);
            }
        }

        InvalidateVisual();
    }

    public void ClearCache()
    {
        _blurCache.Clear();
        _strokeCache.Clear();
    }

    protected override void OnRender(DrawingContext dc)
    {
        base.OnRender(dc);

        foreach (AnnotationItem item in _items)
        {
            DrawItem(dc, item, isLiveDraft: false);
        }

        if (_activeItem is not null)
        {
            DrawItem(dc, _activeItem, isLiveDraft: true);
        }
    }

    private void DrawItem(DrawingContext dc, AnnotationItem item, bool isLiveDraft)
    {
        if (item.Tool == AnnotationTool.Blur)
        {
            DrawBlur(dc, item, isLiveDraft);
            return;
        }

        if (!isLiveDraft)
        {
            if (!_strokeCache.TryGetValue(item, out CachedStroke? cached))
            {
                cached = BuildCachedStroke(item);
                if (cached is not null)
                    _strokeCache[item] = cached;
            }

            if (cached is not null)
            {
                RenderCachedStroke(dc, item, cached);
            }
            return;
        }

        // Active stroke while dragging
        CachedStroke? live = BuildCachedStroke(item);
        if (live is not null)
        {
            RenderCachedStroke(dc, item, live);
        }
    }

    private static void RenderCachedStroke(DrawingContext dc, AnnotationItem item, CachedStroke cached)
    {
        switch (item.Tool)
        {
            case AnnotationTool.Pen:
                if (cached.PrimaryGeometry is not null)
                    dc.DrawGeometry(null, cached.Pen, cached.PrimaryGeometry);
                break;

            case AnnotationTool.Line:
                dc.DrawLine(cached.Pen, item.Start, item.End);
                break;

            case AnnotationTool.Arrow:
                if (cached.PrimaryGeometry is not null)
                    dc.DrawGeometry(null, cached.Pen, cached.PrimaryGeometry);
                if (cached.SecondaryGeometry is not null)
                    dc.DrawGeometry(cached.Brush, null, cached.SecondaryGeometry);
                break;
        }
    }

    private static CachedStroke? BuildCachedStroke(AnnotationItem item)
    {
        switch (item.Tool)
        {
            case AnnotationTool.Pen:
                {
                    if (item.Points.Count < 2) return null;
                    var brush = CreateFrozenBrush(item.Color);
                    var pen = new Pen(brush, item.Thickness)
                    {
                        StartLineCap = PenLineCap.Round,
                        EndLineCap = PenLineCap.Round,
                        LineJoin = PenLineJoin.Round
                    };
                    pen.Freeze();

                    var geo = new StreamGeometry();
                    using (StreamGeometryContext ctx = geo.Open())
                    {
                        ctx.BeginFigure(item.Points[0], isFilled: false, isClosed: false);
                        for (int i = 1; i < item.Points.Count; i++)
                        {
                            ctx.LineTo(item.Points[i], isStroked: true, isSmoothJoin: true);
                        }
                    }
                    geo.Freeze();
                    return new CachedStroke(brush, pen, geo, null);
                }

            case AnnotationTool.Line:
                {
                    var brush = CreateFrozenBrush(item.Color);
                    var pen = new Pen(brush, item.Thickness)
                    {
                        StartLineCap = PenLineCap.Round,
                        EndLineCap = PenLineCap.Round
                    };
                    pen.Freeze();
                    return new CachedStroke(brush, pen, null, null);
                }

            case AnnotationTool.Arrow:
                {
                    if (!ArrowGeometryHelper.TryCompute(
                        item.Start.X, item.Start.Y,
                        item.End.X, item.End.Y,
                        item.Thickness, 12.0,
                        out ArrowGeometry arrow))
                    {
                        return null;
                    }

                    var brush = CreateFrozenBrush(item.Color);
                    var pen = new Pen(brush, item.Thickness)
                    {
                        StartLineCap = PenLineCap.Round,
                        EndLineCap = PenLineCap.Flat
                    };
                    pen.Freeze();

                    var shaftGeo = new StreamGeometry();
                    using (StreamGeometryContext ctx = shaftGeo.Open())
                    {
                        ctx.BeginFigure(item.Start, isFilled: false, isClosed: false);
                        ctx.LineTo(new Point(arrow.ShaftEndX, arrow.ShaftEndY), isStroked: true, isSmoothJoin: false);
                    }
                    shaftGeo.Freeze();

                    var headGeo = new StreamGeometry();
                    using (StreamGeometryContext ctx = headGeo.Open())
                    {
                        ctx.BeginFigure(item.End, isFilled: true, isClosed: true);
                        ctx.LineTo(new Point(arrow.LeftWingX, arrow.LeftWingY), isStroked: false, isSmoothJoin: false);
                        ctx.LineTo(new Point(arrow.RightWingX, arrow.RightWingY), isStroked: false, isSmoothJoin: false);
                    }
                    headGeo.Freeze();

                    return new CachedStroke(brush, pen, shaftGeo, headGeo);
                }

            default:
                return null;
        }
    }

    private void DrawBlur(DrawingContext dc, AnnotationItem item, bool isLiveDraft)
    {
        Rect rect = item.Bounds;
        if (rect.Width < 2 || rect.Height < 2) return;

        if (!isLiveDraft && BlurPreviewFactory is not null)
        {
            if (!_blurCache.TryGetValue(item, out BitmapSource? preview))
            {
                preview = BlurPreviewFactory(rect);
                if (preview is not null)
                    _blurCache[item] = preview;
            }

            if (preview is not null)
            {
                dc.DrawImage(preview, rect);
                return;
            }
        }

        dc.DrawRectangle(BlurDraftFill, BlurDraftPen, rect);
    }

    private static SolidColorBrush CreateFrozenBrush(Color color)
    {
        var b = new SolidColorBrush(color);
        b.Freeze();
        return b;
    }

    private static Pen CreateFrozenDashPen(Color color, double thickness)
    {
        var p = new Pen(CreateFrozenBrush(color), thickness)
        {
            DashStyle = DashStyles.Dash
        };
        p.Freeze();
        return p;
    }
}
