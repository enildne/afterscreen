using Afterscreen.Sender.Input;
using Xunit;

namespace Afterscreen.Sender.Tests;

public class RemoteInputPlayerTests
{
    [Fact]
    public void ReceiverValuesAreBounded()
    {
        Assert.Equal(RemoteInputPlayer.MaxMovePixels, RemoteInputPlayer.ClampInt(1e12, RemoteInputPlayer.MaxMovePixels));
        Assert.Equal(-RemoteInputPlayer.MaxMovePixels, RemoteInputPlayer.ClampInt(-1e12, RemoteInputPlayer.MaxMovePixels));
        Assert.Equal(7, RemoteInputPlayer.ClampInt(7.2, RemoteInputPlayer.MaxMovePixels));
        Assert.Equal(RemoteInputPlayer.MaxWheelDelta, RemoteInputPlayer.WheelDelta(int.MaxValue, false, 1f));
        Assert.Equal(-RemoteInputPlayer.MaxWheelDelta, RemoteInputPlayer.WheelDelta(int.MinValue, true, 2f));
    }

    [Fact]
    public void ANotchIs120AndContinuousScrollIsScaled()
    {
        Assert.Equal(120, RemoteInputPlayer.WheelDelta(1, false, 1f));
        Assert.Equal(-240, RemoteInputPlayer.WheelDelta(-2, false, 1f));
        Assert.Equal(30, RemoteInputPlayer.WheelDelta(10, true, 1f));
    }
}
