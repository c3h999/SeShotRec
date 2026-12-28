namespace SeShotRec.Capture.Annotations;

public readonly record struct ArrowGeometry(
    double ShaftEndX,
    double ShaftEndY,
    double LeftWingX,
    double LeftWingY,
    double RightWingX,
    double RightWingY);

/// <summary>
/// Single source of truth for arrow shaft and head geometry, shared between
/// live WPF preview (AnnotationCanvas) and final GDI+ export (ImageExporter).
/// </summary>
public static class ArrowGeometryHelper
{
    private const double HeadHalfAngleRadians = Math.PI / 6.5; // ~27.7 deg

    public static bool TryCompute(
        double startX,
        double startY,
        double endX,
        double endY,
        double strokeWidth,
        double minHeadLength,
        out ArrowGeometry geometry)
    {
        double dx = endX - startX;
        double dy = endY - startY;
        double len = double.Hypot(dx, dy);
        if (len < 2.0)
        {
            geometry = default;
            return false;
        }

        double headLen = Math.Max(minHeadLength, strokeWidth * 4.2);
        double angle = Math.Atan2(dy, dx);

        double shaftEndX = endX - Math.Cos(angle) * (headLen * 0.6);
        double shaftEndY = endY - Math.Sin(angle) * (headLen * 0.6);

        double leftX = endX - headLen * Math.Cos(angle - HeadHalfAngleRadians);
        double leftY = endY - headLen * Math.Sin(angle - HeadHalfAngleRadians);
        double rightX = endX - headLen * Math.Cos(angle + HeadHalfAngleRadians);
        double rightY = endY - headLen * Math.Sin(angle + HeadHalfAngleRadians);

        geometry = new ArrowGeometry(shaftEndX, shaftEndY, leftX, leftY, rightX, rightY);
        return true;
    }
}
