using System.Drawing;
using Afterscreen.Protocol;

namespace Afterscreen.Sender.Input;

/// <summary>
/// The edge of the sender's own screens the pointer leaves by (port of the Mac <c>InputEdge</c>).
/// Desktop coordinates, top left origin: on Windows, pixels of the virtual desktop.
/// </summary>
public sealed record InputEdge(InputSide Side, float Line, float Start, float Length)
{
    /// <summary>
    /// The edge on <paramref name="side"/>: the streamed (virtual) display's own, when nothing lies beyond it on that side.
    /// Else the edge of the physical screens; a virtual display beside or past it blocks that edge: then the edge of all the
    /// screens, the virtual one's included.
    /// </summary>
    public static InputEdge? At(InputSide side, IReadOnlyList<RectangleF> physical, IReadOnlyList<RectangleF> virtualScreens)
    {
        float Extreme(RectangleF r) => side switch
        {
            InputSide.Right => r.Right,
            InputSide.Left => r.Left,
            InputSide.Top => r.Top,
            _ => r.Bottom,
        };
        float? Outermost(IEnumerable<RectangleF> screens)
        {
            var values = screens.Select(Extreme).ToList();
            if (values.Count == 0) return null;
            return side is InputSide.Right or InputSide.Bottom ? values.Max() : values.Min();
        }
        bool Blocks(RectangleF v, float o) => side switch
        {
            InputSide.Right => v.Left >= o - 1,
            InputSide.Left => v.Right <= o + 1,
            InputSide.Top => v.Bottom <= o + 1,
            _ => v.Top >= o - 1,
        };
        (float Start, float Length) Along(RectangleF r) => side.RunsVertically() ? (r.Top, r.Height) : (r.Left, r.Width);
        // Whether any other screen lies beyond v on side, over some of its length
        bool HasNeighbour(RectangleF v, IEnumerable<RectangleF> all) => all.Any(r =>
        {
            if (r == v) return false;
            var beyond = side switch
            {
                InputSide.Right => r.Left >= v.Right - 1,
                InputSide.Left => r.Right <= v.Left + 1,
                InputSide.Top => r.Bottom <= v.Top + 1,
                _ => r.Top >= v.Bottom - 1,
            };
            var overlap = side.RunsVertically()
                ? Math.Min(r.Bottom, v.Bottom) - Math.Max(r.Top, v.Top)
                : Math.Min(r.Right, v.Right) - Math.Max(r.Left, v.Left);
            return beyond && overlap > 0;
        });

        var everything = physical.Concat(virtualScreens).ToList();
        foreach (var v in virtualScreens)
        {
            if (HasNeighbour(v, everything)) continue;
            var a = Along(v);
            return new InputEdge(side, Extreme(v), a.Start, a.Length);
        }

        IReadOnlyList<RectangleF> screens = physical;
        if (Outermost(physical) is { } outer && virtualScreens.Any(v => Blocks(v, outer))) screens = everything;
        if (screens.Count == 0) screens = virtualScreens;
        // Screens stacked along the edge make one edge: from the first to the last
        if (Outermost(screens) is not { } o) return null;
        var atEdge = screens.Where(s => Extreme(s) == o).ToList();
        if (atEdge.Count == 0) return null;
        var first = atEdge.Min(s => Along(s).Start);
        var last = atEdge.Max(s => Along(s).Start + Along(s).Length);
        return new InputEdge(side, o, first, last - first);
    }

    /// <summary>How far inside the edge <paramref name="p"/> is; negative past it.</summary>
    public float Depth(PointF p) => Side switch
    {
        InputSide.Right => Line - p.X,
        InputSide.Left => p.X - Line,
        InputSide.Top => p.Y - Line,
        _ => Line - p.Y,
    };

    private float Across(PointF p) => Side.RunsVertically() ? p.Y : p.X;

    private bool Within(PointF p) => Across(p) >= Start && Across(p) < Start + Length;

    /// <summary>A move outward at the edge, on the screen that holds it. Any sideways part of the move does not matter.</summary>
    public bool IsPushing(PointF p, float dx, float dy)
    {
        if (!Within(p)) return false;
        return Side switch
        {
            InputSide.Right => dx > 0 && p.X >= Line - 1.5f,
            InputSide.Left => dx < 0 && p.X <= Line + 1.5f,
            InputSide.Top => dy < 0 && p.Y <= Line + 1.5f,
            _ => dy > 0 && p.Y >= Line - 1.5f,
        };
    }

    /// <summary>0..1 along the edge: down for right and left, across for top and bottom.</summary>
    public float Fraction(PointF p) => Math.Min(1, Math.Max(0, (Across(p) - Start) / Math.Max(1, Length)));

    /// <summary>Just inside the edge, <paramref name="fraction"/> of the way along it.</summary>
    public PointF Point(float fraction)
    {
        var a = Start + Math.Min(1, Math.Max(0, fraction)) * (Length - 1);
        return Side switch
        {
            InputSide.Right => new PointF(Line - 2, a),
            InputSide.Left => new PointF(Line + 2, a),
            InputSide.Top => new PointF(a, Line + 2),
            _ => new PointF(a, Line - 2),
        };
    }
}
