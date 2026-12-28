using System.Windows;
using System.Windows.Media;

namespace SeShotRec.Capture.Annotations;

public enum AnnotationTool
{
    Select,
    Pen,
    Line,
    Arrow,
    Blur
}

public sealed class AnnotationItem
{
    public AnnotationTool Tool { get; init; }
    public Color Color { get; init; } = Color.FromRgb(0xE0, 0x5A, 0x68);
    public double Thickness { get; init; } = 3.5;
    public Point Start { get; set; }
    public Point End { get; set; }
    public List<Point> Points { get; } = [];

    public Rect Bounds
    {
        get
        {
            if (Tool == AnnotationTool.Pen && Points.Count > 0)
            {
                double minX = Points[0].X, maxX = Points[0].X;
                double minY = Points[0].Y, maxY = Points[0].Y;
                for (int i = 1; i < Points.Count; i++)
                {
                    Point p = Points[i];
                    if (p.X < minX) minX = p.X;
                    if (p.X > maxX) maxX = p.X;
                    if (p.Y < minY) minY = p.Y;
                    if (p.Y > maxY) maxY = p.Y;
                }
                return new Rect(minX, minY, Math.Max(1, maxX - minX), Math.Max(1, maxY - minY));
            }

            return new Rect(
                Math.Min(Start.X, End.X),
                Math.Min(Start.Y, End.Y),
                Math.Abs(End.X - Start.X),
                Math.Abs(End.Y - Start.Y));
        }
    }
}
