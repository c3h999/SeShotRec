using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;
using System.Windows.Media.Imaging;
using System.Windows.Shapes;
using Microsoft.Win32;
using SeShotRec.Capture;
using SeShotRec.Capture.Annotations;
using SeShotRec.Core.Models;
using SeShotRec.Platform;

namespace SeShotRec.UI.Overlay;

public enum OverlayOutcome
{
    Cancelled,
    CopiedToClipboard,
    SavedToFile,
    StartVideoRecording
}

public sealed record OverlayResult(
    OverlayOutcome Outcome,
    CaptureRegion RegionPx,
    string? SavedFilePath = null,
    bool RecordSystemAudio = true,
    bool RecordMicrophone = true);

public partial class SelectionOverlayWindow : Window
{
    private enum DragMode
    {
        None,
        CreatingSelection,
        MovingSelection,
        ResizingNW,
        ResizingN,
        ResizingNE,
        ResizingE,
        ResizingSE,
        ResizingS,
        ResizingSW,
        ResizingW,
        DrawingAnnotation
    }

    private readonly CapturedScreen _screen;
    private readonly DisplayService _displayService;
    private readonly AppSettings _settings;
    private readonly Func<string?, string> _screenshotPathBuilder;
    private readonly Action<bool, bool>? _onAudioTogglesChanged;
    private readonly AnnotationHistory _history = new();
    private readonly RectangleGeometry _dimFullGeometry = new();
    private readonly RectangleGeometry _dimHoleGeometry = new();
    private readonly CombinedGeometry _dimCombinedGeometry;

    private Rect _selection = Rect.Empty;
    private DragMode _dragMode = DragMode.None;
    private Point _dragStart;
    private Rect _selectionAtDragStart;

    private AnnotationTool _currentTool = AnnotationTool.Select;
    private string _currentColorHex = "#FFE05A68";
    private Color _currentColor = Color.FromRgb(0xE0, 0x5A, 0x68);
    private double _currentThickness = 4.0;
    private AnnotationItem? _activeAnnotation;
    private bool _fullscreenToggledToAll;

    public OverlayResult Result { get; private set; }

    public SelectionOverlayWindow(
        CapturedScreen screen,
        DisplayService displayService,
        AppSettings settings,
        Func<string?, string> screenshotPathBuilder,
        Action<bool, bool>? onAudioTogglesChanged = null)
    {
        InitializeComponent();

        _screen = screen;
        _displayService = displayService;
        _settings = settings;
        _screenshotPathBuilder = screenshotPathBuilder;
        _onAudioTogglesChanged = onAudioTogglesChanged;
        _dimCombinedGeometry = new CombinedGeometry(GeometryCombineMode.Exclude, _dimFullGeometry, _dimHoleGeometry);

        Result = new OverlayResult(OverlayOutcome.Cancelled, default);
        BackgroundImage.Source = _screen.DisplaySource;

        SysAudioToggle.IsChecked = _settings.RecordSystemAudio;
        MicAudioToggle.IsChecked = _settings.RecordMicrophone;
        UpdateAudioToggleVisuals();
        SyncColorAndThicknessSelection();

        _history.Changed += () =>
        {
            UndoBtn.IsEnabled = _history.CanUndo;
            RedoBtn.IsEnabled = _history.CanRedo;
            AnnotationLayer.UpdateAnnotations(_history.Items, _activeAnnotation);
        };

        AnnotationLayer.BlurPreviewFactory = BuildBlurPreview;

        SourceInitialized += (_, _) =>
        {
            WindowExclusionHelper.HideFromAltTab(this);
            WindowExclusionHelper.SetPhysicalBounds(this, _screen.VirtualBoundsPx, activate: true);
        };

        Loaded += (_, _) =>
        {
            UpdateDimMask();
            PositionHintBanner();
            Activate();
            Focus();
        };
    }

    private void PositionHintBanner()
    {
        CaptureRegion curMon = _displayService.GetCurrentMonitorBounds();
        Rect monDip = PhysicalToDipRect(curMon);

        HintBanner.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
        double x = monDip.Left + (monDip.Width - HintBanner.DesiredSize.Width) / 2;
        double y = monDip.Top + 42;
        Canvas.SetLeft(HintBanner, Math.Max(12, x));
        Canvas.SetTop(HintBanner, Math.Max(12, y));
    }

    private Rect PhysicalToDipRect(CaptureRegion px)
    {
        double aw = RootGrid.ActualWidth;
        double ah = RootGrid.ActualHeight;
        if (aw <= 0 || ah <= 0 || _screen.VirtualBoundsPx.Width <= 0 || _screen.VirtualBoundsPx.Height <= 0)
            return new Rect(0, 0, aw, ah);

        double sx = aw / _screen.VirtualBoundsPx.Width;
        double sy = ah / _screen.VirtualBoundsPx.Height;

        return new Rect(
            (px.X - _screen.VirtualBoundsPx.X) * sx,
            (px.Y - _screen.VirtualBoundsPx.Y) * sy,
            px.Width * sx,
            px.Height * sy);
    }

    private CaptureRegion DipRectToPhysical(Rect dip)
    {
        double aw = RootGrid.ActualWidth;
        double ah = RootGrid.ActualHeight;
        if (aw <= 0 || ah <= 0) return _screen.VirtualBoundsPx;

        double sx = _screen.VirtualBoundsPx.Width / aw;
        double sy = _screen.VirtualBoundsPx.Height / ah;

        int x = _screen.VirtualBoundsPx.X + (int)Math.Round(dip.Left * sx);
        int y = _screen.VirtualBoundsPx.Y + (int)Math.Round(dip.Top * sy);
        int w = Math.Max(1, (int)Math.Round(dip.Width * sx));
        int h = Math.Max(1, (int)Math.Round(dip.Height * sy));

        int maxRight = _screen.VirtualBoundsPx.Right;
        int maxBottom = _screen.VirtualBoundsPx.Bottom;
        x = Math.Clamp(x, _screen.VirtualBoundsPx.X, maxRight - 1);
        y = Math.Clamp(y, _screen.VirtualBoundsPx.Y, maxBottom - 1);
        w = Math.Clamp(w, 1, maxRight - x);
        h = Math.Clamp(h, 1, maxBottom - y);

        return new CaptureRegion(x, y, w, h);
    }

    private BitmapSource? BuildBlurPreview(Rect dipRect)
    {
        try
        {
            CaptureRegion px = DipRectToPhysical(dipRect);
            var item = new AnnotationItem
            {
                Tool = AnnotationTool.Blur,
                Start = dipRect.TopLeft,
                End = dipRect.BottomRight
            };
            return ImageExporter.RenderToBitmapSource(_screen, px, dipRect, [item]);
        }
        catch
        {
            return null;
        }
    }

    private bool HasSelection => !_selection.IsEmpty && _selection.Width >= 4 && _selection.Height >= 4;

    private void RootGrid_MouseLeftButtonDown(object sender, MouseButtonEventArgs e)
    {
        ColorPalettePopup.Visibility = Visibility.Collapsed;

        Point pos = e.GetPosition(RootGrid);

        if (e.ClickCount == 2 && !HasSelection)
        {
            SelectMonitorOrAll();
            return;
        }

        if (HasSelection)
        {
            DragMode handleHit = HitTestHandles(pos);
            if (handleHit != DragMode.None)
            {
                _dragMode = handleHit;
                _dragStart = pos;
                _selectionAtDragStart = _selection;
                HideToolbarsDuringDrag();
                RootGrid.CaptureMouse();
                return;
            }

            if (_selection.Contains(pos))
            {
                if (_currentTool == AnnotationTool.Select)
                {
                    _dragMode = DragMode.MovingSelection;
                    _dragStart = pos;
                    _selectionAtDragStart = _selection;
                    HideToolbarsDuringDrag();
                    RootGrid.CaptureMouse();
                    return;
                }

                // Start drawing annotation inside selection
                _dragMode = DragMode.DrawingAnnotation;
                _activeAnnotation = new AnnotationItem
                {
                    Tool = _currentTool,
                    Color = _currentColor,
                    Thickness = _currentThickness,
                    Start = pos,
                    End = pos
                };
                if (_currentTool == AnnotationTool.Pen)
                {
                    _activeAnnotation.Points.Add(pos);
                }
                AnnotationLayer.UpdateAnnotations(_history.Items, _activeAnnotation);
                RootGrid.CaptureMouse();
                return;
            }
        }

        // Clicked outside selection (or first drag) -> start a fresh selection
        _history.Clear();
        AnnotationLayer.ClearCache();
        _dragMode = DragMode.CreatingSelection;
        _dragStart = pos;
        _selection = new Rect(pos, pos);
        HintBanner.Visibility = Visibility.Collapsed;
        HideToolbarsDuringDrag();
        UpdateSelectionVisuals();
        RootGrid.CaptureMouse();
    }

    private void RootGrid_MouseMove(object sender, MouseEventArgs e)
    {
        Point pos = e.GetPosition(RootGrid);
        pos = new Point(
            Math.Clamp(pos.X, 0, RootGrid.ActualWidth),
            Math.Clamp(pos.Y, 0, RootGrid.ActualHeight));

        if (_dragMode == DragMode.None)
        {
            if (IsPointerOverVisibleToolbar())
                return;

            UpdateHoverCursor(pos);
            return;
        }

        switch (_dragMode)
        {
            case DragMode.CreatingSelection:
                _selection = new Rect(_dragStart, pos);
                UpdateSelectionVisuals();
                break;

            case DragMode.MovingSelection:
                {
                    double dx = pos.X - _dragStart.X;
                    double dy = pos.Y - _dragStart.Y;
                    double newX = Math.Clamp(_selectionAtDragStart.X + dx, 0, Math.Max(0, RootGrid.ActualWidth - _selectionAtDragStart.Width));
                    double newY = Math.Clamp(_selectionAtDragStart.Y + dy, 0, Math.Max(0, RootGrid.ActualHeight - _selectionAtDragStart.Height));
                    _selection = new Rect(newX, newY, _selectionAtDragStart.Width, _selectionAtDragStart.Height);
                    UpdateSelectionVisuals();
                    break;
                }

            case DragMode.ResizingNW:
            case DragMode.ResizingN:
            case DragMode.ResizingNE:
            case DragMode.ResizingE:
            case DragMode.ResizingSE:
            case DragMode.ResizingS:
            case DragMode.ResizingSW:
            case DragMode.ResizingW:
                ApplyResize(_dragMode, pos);
                UpdateSelectionVisuals();
                break;

            case DragMode.DrawingAnnotation:
                if (_activeAnnotation is not null)
                {
                    Point clamped = new(
                        Math.Clamp(pos.X, _selection.Left, _selection.Right),
                        Math.Clamp(pos.Y, _selection.Top, _selection.Bottom));

                    if (_activeAnnotation.Tool == AnnotationTool.Pen)
                    {
                        if (_activeAnnotation.Points.Count == 0 ||
                            double.Hypot(clamped.X - _activeAnnotation.Points[^1].X, clamped.Y - _activeAnnotation.Points[^1].Y) >= 1.5)
                        {
                            _activeAnnotation.Points.Add(clamped);
                        }
                    }
                    else
                    {
                        _activeAnnotation.End = clamped;
                    }
                    AnnotationLayer.UpdateAnnotations(_history.Items, _activeAnnotation);
                }
                break;
        }
    }

    private void RootGrid_MouseLeftButtonUp(object sender, MouseButtonEventArgs e)
    {
        if (_dragMode == DragMode.None) return;

        DragMode finishedMode = _dragMode;
        _dragMode = DragMode.None;
        RootGrid.ReleaseMouseCapture();

        if (finishedMode == DragMode.DrawingAnnotation)
        {
            if (_activeAnnotation is not null)
            {
                bool valid = _activeAnnotation.Tool switch
                {
                    AnnotationTool.Pen => _activeAnnotation.Points.Count >= 2,
                    _ => double.Hypot(_activeAnnotation.End.X - _activeAnnotation.Start.X,
                                      _activeAnnotation.End.Y - _activeAnnotation.Start.Y) >= 3
                };

                AnnotationItem finished = _activeAnnotation;
                _activeAnnotation = null;
                if (valid)
                {
                    _history.Add(finished);
                }
                else
                {
                    AnnotationLayer.UpdateAnnotations(_history.Items, null);
                }
            }
            return;
        }

        if (!HasSelection)
        {
            _selection = Rect.Empty;
            HintBanner.Visibility = Visibility.Visible;
            UpdateSelectionVisuals();
            return;
        }

        ShowAndPositionToolbars();
    }

    private void RootGrid_MouseRightButtonDown(object sender, MouseButtonEventArgs e)
    {
        if (HasSelection)
        {
            _selection = Rect.Empty;
            _history.Clear();
            AnnotationLayer.ClearCache();
            HintBanner.Visibility = Visibility.Visible;
            DrawingToolbar.Visibility = Visibility.Collapsed;
            ActionToolbar.Visibility = Visibility.Collapsed;
            ColorPalettePopup.Visibility = Visibility.Collapsed;
            UpdateSelectionVisuals();
        }
        else
        {
            CancelAndClose();
        }
    }

    private void ApplyResize(DragMode mode, Point pos)
    {
        double left = _selectionAtDragStart.Left;
        double top = _selectionAtDragStart.Top;
        double right = _selectionAtDragStart.Right;
        double bottom = _selectionAtDragStart.Bottom;

        if (mode is DragMode.ResizingNW or DragMode.ResizingW or DragMode.ResizingSW) left = pos.X;
        if (mode is DragMode.ResizingNE or DragMode.ResizingE or DragMode.ResizingSE) right = pos.X;
        if (mode is DragMode.ResizingNW or DragMode.ResizingN or DragMode.ResizingNE) top = pos.Y;
        if (mode is DragMode.ResizingSW or DragMode.ResizingS or DragMode.ResizingSE) bottom = pos.Y;

        double x1 = Math.Min(left, right);
        double x2 = Math.Max(left, right);
        double y1 = Math.Min(top, bottom);
        double y2 = Math.Max(top, bottom);

        _selection = new Rect(x1, y1, Math.Max(4, x2 - x1), Math.Max(4, y2 - y1));
    }

    private bool IsPointerOverVisibleToolbar() =>
        (ActionToolbar.Visibility == Visibility.Visible && ActionToolbar.IsMouseOver) ||
        (DrawingToolbar.Visibility == Visibility.Visible && DrawingToolbar.IsMouseOver) ||
        (ColorPalettePopup.Visibility == Visibility.Visible && ColorPalettePopup.IsMouseOver);

    private DragMode HitTestHandles(Point pos)
    {
        const double r = 11.0;
        const double edge = 5.5;
        var s = _selection;

        bool Near(double px, double py) => Math.Abs(pos.X - px) <= r && Math.Abs(pos.Y - py) <= r;

        // 4 corners take highest priority
        if (Near(s.Left, s.Top)) return DragMode.ResizingNW;
        if (Near(s.Right, s.Top)) return DragMode.ResizingNE;
        if (Near(s.Right, s.Bottom)) return DragMode.ResizingSE;
        if (Near(s.Left, s.Bottom)) return DragMode.ResizingSW;

        // 4 edge midpoints
        double midX = s.Left + s.Width / 2;
        double midY = s.Top + s.Height / 2;
        if (Near(midX, s.Top)) return DragMode.ResizingN;
        if (Near(s.Right, midY)) return DragMode.ResizingE;
        if (Near(midX, s.Bottom)) return DragMode.ResizingS;
        if (Near(s.Left, midY)) return DragMode.ResizingW;

        // Full border edges for effortless resizing anywhere along a side
        if (pos.X >= s.Left + r && pos.X <= s.Right - r)
        {
            if (Math.Abs(pos.Y - s.Top) <= edge) return DragMode.ResizingN;
            if (Math.Abs(pos.Y - s.Bottom) <= edge) return DragMode.ResizingS;
        }
        if (pos.Y >= s.Top + r && pos.Y <= s.Bottom - r)
        {
            if (Math.Abs(pos.X - s.Left) <= edge) return DragMode.ResizingW;
            if (Math.Abs(pos.X - s.Right) <= edge) return DragMode.ResizingE;
        }

        return DragMode.None;
    }

    private void UpdateHoverCursor(Point pos)
    {
        if (!HasSelection)
        {
            Cursor = Cursors.Cross;
            return;
        }

        DragMode h = HitTestHandles(pos);
        Cursor = h switch
        {
            DragMode.ResizingNW or DragMode.ResizingSE => Cursors.SizeNWSE,
            DragMode.ResizingNE or DragMode.ResizingSW => Cursors.SizeNESW,
            DragMode.ResizingN or DragMode.ResizingS => Cursors.SizeNS,
            DragMode.ResizingE or DragMode.ResizingW => Cursors.SizeWE,
            _ when _selection.Contains(pos) => _currentTool == AnnotationTool.Select ? Cursors.SizeAll : Cursors.Cross,
            _ => Cursors.Cross
        };
    }

    private void UpdateSelectionVisuals()
    {
        UpdateDimMask();

        if (!HasSelection)
        {
            SelectionBorderOuter.Visibility = Visibility.Collapsed;
            DimensionBadge.Visibility = Visibility.Collapsed;
            SetHandlesVisibility(Visibility.Collapsed);
            AnnotationLayer.Clip = null;
            return;
        }

        AnnotationLayer.Clip = new RectangleGeometry(_selection);

        SelectionBorderOuter.Visibility = Visibility.Visible;
        Canvas.SetLeft(SelectionBorderOuter, _selection.Left);
        Canvas.SetTop(SelectionBorderOuter, _selection.Top);
        SelectionBorderOuter.Width = _selection.Width;
        SelectionBorderOuter.Height = _selection.Height;

        PositionHandle(HandleNW, _selection.Left, _selection.Top);
        PositionHandle(HandleN, _selection.Left + _selection.Width / 2, _selection.Top);
        PositionHandle(HandleNE, _selection.Right, _selection.Top);
        PositionHandle(HandleE, _selection.Right, _selection.Top + _selection.Height / 2);
        PositionHandle(HandleSE, _selection.Right, _selection.Bottom);
        PositionHandle(HandleS, _selection.Left + _selection.Width / 2, _selection.Bottom);
        PositionHandle(HandleSW, _selection.Left, _selection.Bottom);
        PositionHandle(HandleW, _selection.Left, _selection.Top + _selection.Height / 2);
        SetHandlesVisibility(Visibility.Visible);

        CaptureRegion px = DipRectToPhysical(_selection);
        DimensionText.Text = $"{px.Width} × {px.Height}";
        DimensionBadge.Visibility = Visibility.Visible;
        DimensionBadge.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));

        double badgeX = Math.Clamp(_selection.Left, 6, Math.Max(6, RootGrid.ActualWidth - DimensionBadge.DesiredSize.Width - 6));
        double badgeY = _selection.Top - DimensionBadge.DesiredSize.Height - 8;
        if (badgeY < 6) badgeY = _selection.Top + 8;
        Canvas.SetLeft(DimensionBadge, badgeX);
        Canvas.SetTop(DimensionBadge, badgeY);
    }

    private static void PositionHandle(Rectangle handle, double cx, double cy)
    {
        Canvas.SetLeft(handle, cx - handle.Width / 2);
        Canvas.SetTop(handle, cy - handle.Height / 2);
    }

    private void SetHandlesVisibility(Visibility v)
    {
        HandleNW.Visibility = v;
        HandleN.Visibility = v;
        HandleNE.Visibility = v;
        HandleE.Visibility = v;
        HandleSE.Visibility = v;
        HandleS.Visibility = v;
        HandleSW.Visibility = v;
        HandleW.Visibility = v;
    }

    private void UpdateDimMask()
    {
        _dimFullGeometry.Rect = new Rect(0, 0, Math.Max(1, RootGrid.ActualWidth), Math.Max(1, RootGrid.ActualHeight));
        if (HasSelection)
        {
            _dimHoleGeometry.Rect = _selection;
            if (!ReferenceEquals(DimMaskPath.Data, _dimCombinedGeometry))
                DimMaskPath.Data = _dimCombinedGeometry;
        }
        else
        {
            if (!ReferenceEquals(DimMaskPath.Data, _dimFullGeometry))
                DimMaskPath.Data = _dimFullGeometry;
        }
    }

    private void HideToolbarsDuringDrag()
    {
        DrawingToolbar.Visibility = Visibility.Collapsed;
        ActionToolbar.Visibility = Visibility.Collapsed;
        ColorPalettePopup.Visibility = Visibility.Collapsed;
    }

    private void ShowAndPositionToolbars()
    {
        if (!HasSelection) return;

        DrawingToolbar.Visibility = Visibility.Visible;
        ActionToolbar.Visibility = Visibility.Visible;

        DrawingToolbar.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
        ActionToolbar.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));

        double aw = RootGrid.ActualWidth;
        double ah = RootGrid.ActualHeight;
        const double gap = 18;

        // Horizontal Action Bar: prefer below selection (right-aligned, or centered if wider than selection)
        Size actSize = ActionToolbar.DesiredSize;
        double actX = _selection.Right - actSize.Width;
        double actY = _selection.Bottom + gap;

        if (actY + actSize.Height > ah - 8)
        {
            double aboveY = _selection.Top - actSize.Height - gap;
            actY = aboveY >= 8 ? aboveY : Math.Max(8, _selection.Bottom - actSize.Height - gap);
        }
        actX = Math.Clamp(actX, 8, Math.Max(8, aw - actSize.Width - 8));

        Canvas.SetLeft(ActionToolbar, actX);
        Canvas.SetTop(ActionToolbar, actY);

        // Vertical Labeled Tools Bar: prefer right of selection
        Size drawSize = DrawingToolbar.DesiredSize;
        double drawX = _selection.Right + gap;
        double drawY = _selection.Bottom - drawSize.Height;

        if (drawX + drawSize.Width > aw - 8)
        {
            double leftX = _selection.Left - drawSize.Width - gap;
            drawX = leftX >= 8 ? leftX : Math.Max(8, _selection.Right - drawSize.Width - gap);
        }
        drawY = Math.Clamp(drawY, 8, Math.Max(8, ah - drawSize.Height - 8));

        Rect actRect = new(actX, actY, actSize.Width, actSize.Height);
        Rect drawRect = new(drawX, drawY, drawSize.Width, drawSize.Height);
        if (actRect.IntersectsWith(drawRect) && drawY + drawSize.Height > actY - gap)
        {
            drawY = Math.Max(8, actY - drawSize.Height - gap);
        }

        Canvas.SetLeft(DrawingToolbar, drawX);
        Canvas.SetTop(DrawingToolbar, drawY);

        FadeInToolbar(ActionToolbar);
        FadeInToolbar(DrawingToolbar);
    }

    private static void FadeInToolbar(UIElement element)
    {
        if (!SystemParameters.ClientAreaAnimation)
        {
            element.BeginAnimation(OpacityProperty, null);
            element.Opacity = 1.0;
            return;
        }

        var anim = new DoubleAnimation(0.0, 1.0, TimeSpan.FromMilliseconds(130))
        {
            EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut }
        };
        element.BeginAnimation(OpacityProperty, anim);
    }

    private void SelectTool(AnnotationTool tool)
    {
        _currentTool = tool;

        ToolSelectBtn.IsChecked = tool == AnnotationTool.Select;
        ToolPenBtn.IsChecked = tool == AnnotationTool.Pen;
        ToolLineBtn.IsChecked = tool == AnnotationTool.Line;
        ToolArrowBtn.IsChecked = tool == AnnotationTool.Arrow;
        ToolBlurBtn.IsChecked = tool == AnnotationTool.Blur;
    }

    private void ToolButton_Click(object sender, RoutedEventArgs e)
    {
        if (sender is ToggleButton btn && btn.Tag is string tag && Enum.TryParse<AnnotationTool>(tag, out var tool))
        {
            SelectTool(tool);
        }
    }

    private void ColorPickerBtn_Click(object sender, RoutedEventArgs e)
    {
        if (ColorPalettePopup.Visibility == Visibility.Visible)
        {
            ColorPalettePopup.Visibility = Visibility.Collapsed;
            return;
        }

        ColorPalettePopup.Visibility = Visibility.Visible;
        ColorPalettePopup.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));

        double barLeft = Canvas.GetLeft(DrawingToolbar);
        double barTop = Canvas.GetTop(DrawingToolbar);
        double x = barLeft - ColorPalettePopup.DesiredSize.Width - 8;
        if (x < 8) x = barLeft + DrawingToolbar.ActualWidth + 8;
        double y = Math.Clamp(barTop + 120, 8, Math.Max(8, RootGrid.ActualHeight - ColorPalettePopup.DesiredSize.Height - 8));

        Canvas.SetLeft(ColorPalettePopup, x);
        Canvas.SetTop(ColorPalettePopup, y);
    }

    private void ColorSwatch_Click(object sender, RoutedEventArgs e)
    {
        if (sender is Button btn && btn.Tag is string hex)
        {
            _currentColorHex = hex;
            _currentColor = (Color)ColorConverter.ConvertFromString(hex);
            CurrentColorDot.Fill = new SolidColorBrush(_currentColor);
            SyncColorAndThicknessSelection();
            ColorPalettePopup.Visibility = Visibility.Collapsed;
        }
    }

    private void Thickness_Click(object sender, RoutedEventArgs e)
    {
        if (sender is Button btn && btn.Tag is string s && double.TryParse(s, out double val))
        {
            _currentThickness = val;
            SyncColorAndThicknessSelection();
            ColorPalettePopup.Visibility = Visibility.Collapsed;
        }
    }

    private void SyncColorAndThicknessSelection()
    {
        var activeBg = TryFindResource("ActivePillBgBrush") as Brush ?? Brushes.Transparent;
        var activeBorder = TryFindResource("ActivePillBorderBrush") as Brush ?? Brushes.Transparent;

        foreach (UIElement child in ColorSwatchesGrid.Children)
        {
            if (child is Button b)
            {
                bool active = string.Equals(b.Tag as string, _currentColorHex, StringComparison.OrdinalIgnoreCase);
                b.Background = active ? activeBg : Brushes.Transparent;
                b.BorderBrush = active ? activeBorder : Brushes.Transparent;
            }
        }

        foreach (UIElement child in ThicknessGrid.Children)
        {
            if (child is Button b && b.Tag is string s && double.TryParse(s, out double val))
            {
                bool active = Math.Abs(val - _currentThickness) < 0.1;
                b.Background = active ? activeBg : Brushes.Transparent;
                b.BorderBrush = active ? activeBorder : Brushes.Transparent;
            }
        }
    }

    private void UndoBtn_Click(object sender, RoutedEventArgs e) => _history.Undo();
    private void RedoBtn_Click(object sender, RoutedEventArgs e) => _history.Redo();

    private void AudioToggle_Click(object sender, RoutedEventArgs e)
    {
        UpdateAudioToggleVisuals();
        _onAudioTogglesChanged?.Invoke(
            SysAudioToggle.IsChecked == true,
            MicAudioToggle.IsChecked == true);
    }

    private void UpdateAudioToggleVisuals()
    {
        bool sysOn = SysAudioToggle.IsChecked == true;
        bool micOn = MicAudioToggle.IsChecked == true;

        SysAudioIcon.Kind = sysOn ? "sound-high" : "sound-off";
        SysAudioToggle.ToolTip = sysOn ? "Системный звук: ВКЛ" : "Системный звук: ВЫКЛ";

        MicAudioIcon.Kind = micOn ? "microphone" : "microphone-mute";
        MicAudioToggle.ToolTip = micOn ? "Микрофон: ВКЛ" : "Микрофон: ВЫКЛ";
    }

    private void SelectMonitorOrAll()
    {
        var monitors = _displayService.GetAllMonitorBounds();
        CaptureRegion target;
        if (monitors.Count > 1 && _fullscreenToggledToAll)
        {
            target = _screen.VirtualBoundsPx;
            _fullscreenToggledToAll = false;
        }
        else
        {
            target = _displayService.GetCurrentMonitorBounds();
            _fullscreenToggledToAll = monitors.Count > 1;
        }

        _selection = PhysicalToDipRect(target);
        HintBanner.Visibility = Visibility.Collapsed;
        UpdateSelectionVisuals();
        ShowAndPositionToolbars();
    }

    private void FullscreenBtn_Click(object sender, RoutedEventArgs e) => SelectMonitorOrAll();
    private void CopyBtn_Click(object sender, RoutedEventArgs e) => ExecuteCopy();

    private void SaveBtn_Click(object sender, RoutedEventArgs e)
    {
        bool forceDialog = Keyboard.Modifiers.HasFlag(ModifierKeys.Shift) || !_settings.QuickSaveOnCtrlS;
        ExecuteSave(forceDialog);
    }

    private void RecordVideoBtn_Click(object sender, RoutedEventArgs e)
    {
        if (!HasSelection) return;

        CaptureRegion regionPx = DipRectToPhysical(_selection);
        Result = new OverlayResult(
            OverlayOutcome.StartVideoRecording,
            regionPx,
            RecordSystemAudio: SysAudioToggle.IsChecked == true,
            RecordMicrophone: MicAudioToggle.IsChecked == true);
        Close();
    }

    private void CancelBtn_Click(object sender, RoutedEventArgs e) => CancelAndClose();

    private void Toolbar_SwallowMouse(object sender, MouseButtonEventArgs e) => e.Handled = true;

    private void ExecuteCopy()
    {
        if (!HasSelection) return;

        try
        {
            CaptureRegion regionPx = DipRectToPhysical(_selection);
            BitmapSource rendered = ImageExporter.RenderToBitmapSource(_screen, regionPx, _selection, _history.Items);
            ClipboardService.CopyImage(rendered);

            Result = new OverlayResult(OverlayOutcome.CopiedToClipboard, regionPx);
            Close();
        }
        catch (Exception ex)
        {
            Topmost = false;
            MessageBox.Show($"Не удалось скопировать скриншот:\n{ex.Message}", "SeShotRec", MessageBoxButton.OK, MessageBoxImage.Error);
            Topmost = true;
        }
    }

    private void ExecuteSave(bool showDialog)
    {
        if (!HasSelection) return;

        try
        {
            CaptureRegion regionPx = DipRectToPhysical(_selection);
            string targetPath;

            if (showDialog)
            {
                string suggested = _screenshotPathBuilder(null);
                var dlg = new SaveFileDialog
                {
                    Title = "Сохранить скриншот — SeShotRec",
                    InitialDirectory = System.IO.Path.GetDirectoryName(suggested),
                    FileName = System.IO.Path.GetFileName(suggested),
                    Filter = "PNG изображение (*.png)|*.png|JPEG изображение (*.jpg)|*.jpg",
                    FilterIndex = _settings.ImageFormat.Equals("jpg", StringComparison.OrdinalIgnoreCase) ? 2 : 1
                };

                Topmost = false;
                bool? ok = dlg.ShowDialog(this);
                Topmost = true;
                if (ok != true) return;
                targetPath = dlg.FileName;
            }
            else
            {
                targetPath = _screenshotPathBuilder(null);
            }

            using var bmp = ImageExporter.RenderAnnotatedRegion(_screen, regionPx, _selection, _history.Items);
            ImageExporter.SaveToFile(bmp, targetPath);

            Result = new OverlayResult(OverlayOutcome.SavedToFile, regionPx, targetPath);
            Close();
        }
        catch (Exception ex)
        {
            Topmost = false;
            MessageBox.Show($"Не удалось сохранить скриншот:\n{ex.Message}", "SeShotRec", MessageBoxButton.OK, MessageBoxImage.Error);
            Topmost = true;
        }
    }

    private void CancelAndClose()
    {
        Result = new OverlayResult(OverlayOutcome.Cancelled, default);
        Close();
    }

    private void Window_KeyDown(object sender, KeyEventArgs e)
    {
        ModifierKeys mods = Keyboard.Modifiers;

        if (e.Key == Key.Escape)
        {
            CancelAndClose();
            e.Handled = true;
            return;
        }

        if (mods == ModifierKeys.Control)
        {
            switch (e.Key)
            {
                case Key.A:
                    SelectMonitorOrAll();
                    e.Handled = true;
                    return;
                case Key.C:
                    ExecuteCopy();
                    e.Handled = true;
                    return;
                case Key.S:
                    ExecuteSave(!_settings.QuickSaveOnCtrlS);
                    e.Handled = true;
                    return;
                case Key.Z:
                    _history.Undo();
                    e.Handled = true;
                    return;
                case Key.Y:
                    _history.Redo();
                    e.Handled = true;
                    return;
            }
        }
        else if (mods == (ModifierKeys.Control | ModifierKeys.Shift) && e.Key == Key.S)
        {
            ExecuteSave(showDialog: true);
            e.Handled = true;
            return;
        }
        else if (mods == ModifierKeys.None)
        {
            switch (e.Key)
            {
                case Key.Enter when HasSelection:
                    ExecuteCopy();
                    e.Handled = true;
                    return;
                case Key.V: SelectTool(AnnotationTool.Select); e.Handled = true; return;
                case Key.P: SelectTool(AnnotationTool.Pen); e.Handled = true; return;
                case Key.L: SelectTool(AnnotationTool.Line); e.Handled = true; return;
                case Key.A: SelectTool(AnnotationTool.Arrow); e.Handled = true; return;
                case Key.B: SelectTool(AnnotationTool.Blur); e.Handled = true; return;
            }
        }
    }
}
