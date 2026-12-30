using System.Drawing;
using Afterscreen.Protocol;

namespace Afterscreen.Sender.Input;

/// <summary>
/// This PC played by the receiver's own keyboard and mouse: when its pointer goes back to the receiver (port of the Mac
/// <c>InputReturnGate</c>, without the seam between two displays, which this sender does not have). It goes back by the
/// same edge this PC's own input leaves by.
/// </summary>
public sealed class InputReturnGate
{
    /// <summary>How far the pointer is pushed past the edge before it goes, and how much of that one move may add.</summary>
    public const float Resistance = 30, Step = 12;

    private float _total;
    // At a top or bottom edge input comes in where it leaves: not until the pointer has been away from it
    private bool _armed = true;

    /// <summary>Input arrives; <paramref name="edge"/>: the one it may leave by, null when there is none.</summary>
    public void Enter(InputEdge? edge)
    {
        _total = 0;
        _armed = edge?.Side.RunsVertically() ?? true;
    }

    /// <summary>
    /// One move about to be played. <paramref name="p"/>: the pointer before it; <paramref name="held"/>: a button is down, so
    /// a drag stays here. Null: play it. Else the input goes back, this far along the edge.
    /// </summary>
    public float? Move(float dx, float dy, PointF p, bool held, InputEdge? edge)
    {
        if (held)
        {
            _total = 0;
            return null;
        }
        if (edge is null) return null;
        if (!_armed)
        {
            _armed = edge.Depth(p) > InputRouter.ArmDepth;
            return null;
        }
        if (!edge.IsPushing(p, dx, dy))
        {
            // A move along the edge ends the push
            if (edge.Side.RunsVertically() ? dx != 0 : dy != 0) _total = 0;
            return null;
        }
        _total += Math.Min(Step, Math.Abs(edge.Side.RunsVertically() ? dx : dy));
        if (_total < Resistance) return null;
        _total = 0;
        return edge.Fraction(p);
    }
}
