using System.Drawing;
using Afterscreen.Protocol;
using Afterscreen.Sender.Input;
using Xunit;

namespace Afterscreen.Sender.Tests;

public class InputReturnGateTests
{
    private static readonly InputEdge Right = new(InputSide.Right, 1000, 0, 800);
    private static readonly InputEdge Top = new(InputSide.Top, 0, 0, 1000);
    private static readonly PointF AtRight = new(999, 400);

    private static InputReturnGate Entered(InputEdge? edge)
    {
        var gate = new InputReturnGate();
        gate.Enter(edge);
        return gate;
    }

    [Fact]
    public void ThePushMustReachTheResistanceAndOneMoveAddsOnlyAStep()
    {
        var gate = Entered(Right);
        Assert.Null(gate.Move(500, 0, AtRight, false, Right));
        Assert.Null(gate.Move(500, 0, AtRight, false, Right));
        Assert.Equal(0.5f, gate.Move(500, 0, AtRight, false, Right));
    }

    [Fact]
    public void AMoveAlongTheEdgeStartsThePushAgain()
    {
        var gate = Entered(Right);
        Assert.Null(gate.Move(12, 0, AtRight, false, Right));
        Assert.Null(gate.Move(12, 0, AtRight, false, Right));
        Assert.Null(gate.Move(-1, 3, AtRight, false, Right));
        Assert.Null(gate.Move(12, 0, AtRight, false, Right));
    }

    [Fact]
    public void ADragStaysAndSoDoesAPointerAwayFromTheEdge()
    {
        var gate = Entered(Right);
        for (var i = 0; i < 5; i++) Assert.Null(gate.Move(12, 0, AtRight, true, Right));
        for (var i = 0; i < 5; i++) Assert.Null(gate.Move(12, 0, new PointF(500, 400), false, Right));
        for (var i = 0; i < 5; i++) Assert.Null(gate.Move(12, 0, AtRight, false, null));
    }

    [Fact]
    public void ATopEdgeIsArmedOnlyAfterThePointerHasBeenAway()
    {
        var gate = Entered(Top);
        for (var i = 0; i < 5; i++) Assert.Null(gate.Move(0, -12, new PointF(500, 1), false, Top));
        Assert.Null(gate.Move(0, 20, new PointF(500, 40), false, Top));
        Assert.Null(gate.Move(0, -12, new PointF(500, 1), false, Top));
        Assert.Null(gate.Move(0, -12, new PointF(500, 1), false, Top));
        Assert.Equal(0.5f, gate.Move(0, -12, new PointF(500, 1), false, Top));
    }
}
