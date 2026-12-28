namespace SeShotRec.UI.Controls;

internal abstract record LucidePrimitive;
internal sealed record LucidePath(string Data) : LucidePrimitive;
internal sealed record LucideLine(double X1, double Y1, double X2, double Y2) : LucidePrimitive;
internal sealed record LucideRect(double X, double Y, double W, double H, double Rx, double Ry) : LucidePrimitive;
internal sealed record LucideCircle(double Cx, double Cy, double R) : LucidePrimitive;
internal sealed record LucidePoly(string Points, bool Closed) : LucidePrimitive;

internal static class LucideIconData
{
    public static readonly IReadOnlyDictionary<string, LucidePrimitive[]> Icons = new Dictionary<string, LucidePrimitive[]>(StringComparer.OrdinalIgnoreCase)
    {
        ["alert-circle"] = [new LucideCircle(12, 12, 10), new LucideLine(12, 8, 12, 12), new LucideLine(12, 16, 12.01, 16)],
        ["arrow-up-right"] = [new LucidePath("M7 7h10v10"), new LucidePath("M7 17 17 7")],
        ["camera"] = [new LucidePath("M13.997 4a2 2 0 0 1 1.76 1.05l.486.9A2 2 0 0 0 18.003 7H20a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V9a2 2 0 0 1 2-2h1.997a2 2 0 0 0 1.759-1.048l.489-.904A2 2 0 0 1 10.004 4z"), new LucideCircle(12, 13, 3)],
        ["check"] = [new LucidePath("M20 6 9 17l-5-5")],
        ["copy"] = [new LucideRect(8, 8, 14, 14, 2, 2), new LucidePath("M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2")],
        ["external-link"] = [new LucidePath("M15 3h6v6"), new LucidePath("M10 14 21 3"), new LucidePath("M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6")],
        ["film"] = [new LucideRect(3, 3, 18, 18, 2, 2), new LucidePath("M7 3v18"), new LucidePath("M3 7.5h4"), new LucidePath("M3 12h18"), new LucidePath("M3 16.5h4"), new LucidePath("M17 3v18"), new LucidePath("M17 7.5h4"), new LucidePath("M17 16.5h4")],
        ["folder-open"] = [new LucidePath("m6 14 1.5-2.9A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.54 6a2 2 0 0 1-1.95 1.5H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H18a2 2 0 0 1 2 2v2")],
        ["grid-3x3"] = [new LucideRect(3, 3, 18, 18, 2, 2), new LucidePath("M3 9h18"), new LucidePath("M3 15h18"), new LucidePath("M9 3v18"), new LucidePath("M15 3v18")],
        ["grip-vertical"] = [new LucideCircle(9, 12, 1), new LucideCircle(9, 5, 1), new LucideCircle(9, 19, 1), new LucideCircle(15, 12, 1), new LucideCircle(15, 5, 1), new LucideCircle(15, 19, 1)],
        ["keyboard"] = [new LucidePath("M10 8h.01"), new LucidePath("M12 12h.01"), new LucidePath("M14 8h.01"), new LucidePath("M16 12h.01"), new LucidePath("M18 8h.01"), new LucidePath("M6 8h.01"), new LucidePath("M7 16h10"), new LucidePath("M8 12h.01"), new LucideRect(2, 4, 20, 16, 2, 2)],
        ["maximize"] = [new LucidePath("M8 3H5a2 2 0 0 0-2 2v3"), new LucidePath("M21 8V5a2 2 0 0 0-2-2h-3"), new LucidePath("M3 16v3a2 2 0 0 0 2 2h3"), new LucidePath("M16 21h3a2 2 0 0 0 2-2v-3")],
        ["mic"] = [new LucidePath("M12 19v3"), new LucidePath("M19 10v2a7 7 0 0 1-14 0v-2"), new LucideRect(9, 2, 6, 13, 3, 3)],
        ["mic-off"] = [new LucidePath("M12 19v3"), new LucidePath("M15 9.34V5a3 3 0 0 0-5.68-1.33"), new LucidePath("M16.95 16.95A7 7 0 0 1 5 12v-2"), new LucidePath("M18.89 13.23A7 7 0 0 0 19 12v-2"), new LucidePath("m2 2 20 20"), new LucidePath("M9 9v3a3 3 0 0 0 5.12 2.12")],
        ["mouse-pointer-2"] = [new LucidePath("M13.97 15.76a3 3 0 0 1 1.8-1.8l5.71-2.08a1 1 0 0 0-.1-1.8l-17-7a1 1 0 0 0-1.3 1.3l7 17a1 1 0 0 0 1.86-.04z")],
        ["pause"] = [new LucideRect(14, 3, 5, 18, 1, 1), new LucideRect(5, 3, 5, 18, 1, 1)],
        ["pencil"] = [new LucidePath("M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z"), new LucidePath("m15 5 4 4")],
        ["play"] = [new LucidePath("M5 5a2 2 0 0 1 3.008-1.728l11.997 6.998a2 2 0 0 1 .003 3.458l-12 7A2 2 0 0 1 5 19z")],
        ["redo-2"] = [new LucidePath("m15 14 5-5-5-5"), new LucidePath("M20 9H9.5A5.5 5.5 0 0 0 4 14.5 5.5 5.5 0 0 0 9.5 20H13")],
        ["save"] = [new LucidePath("M15.2 3a2 2 0 0 1 1.4.6l3.8 3.8a2 2 0 0 1 .6 1.4V19a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z"), new LucidePath("M17 21v-7a1 1 0 0 0-1-1H8a1 1 0 0 0-1 1v7"), new LucidePath("M7 3v4a1 1 0 0 0 1 1h7")],
        ["slash"] = [new LucidePath("M22 2 2 22")],
        ["sliders-horizontal"] = [new LucidePath("M10 5H3"), new LucidePath("M12 19H3"), new LucidePath("M14 3v4"), new LucidePath("M16 17v4"), new LucidePath("M21 12h-9"), new LucidePath("M21 19h-5"), new LucidePath("M21 5h-7"), new LucidePath("M8 10v4"), new LucidePath("M8 12H3")],
        ["square"] = [new LucideRect(3, 3, 18, 18, 2, 2)],
        ["trash-2"] = [new LucidePath("M10 11v6"), new LucidePath("M14 11v6"), new LucidePath("M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6"), new LucidePath("M3 6h18"), new LucidePath("M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2")],
        ["undo-2"] = [new LucidePath("M9 14 4 9l5-5"), new LucidePath("M4 9h10.5a5.5 5.5 0 0 1 5.5 5.5 5.5 5.5 0 0 1-5.5 5.5H11")],
        ["video"] = [new LucidePath("m16 13 5.223 3.482a.5.5 0 0 0 .777-.416V7.87a.5.5 0 0 0-.752-.432L16 10.5"), new LucideRect(2, 6, 14, 12, 2, 2)],
        ["volume-2"] = [new LucidePath("M11 4.702a.705.705 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.705.705 0 0 0 11 19.298z"), new LucidePath("M16 9a5 5 0 0 1 0 6"), new LucidePath("M19.364 18.364a9 9 0 0 0 0-12.728")],
        ["volume-x"] = [new LucidePath("M11 4.702a.7.7 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.7.7 0 0 0 11 19.298z"), new LucidePath("m16.5 14.5 5-5"), new LucidePath("m16.5 9.5 5 5")],
        ["x"] = [new LucidePath("M18 6 6 18"), new LucidePath("m6 6 12 12")],
    };
}
