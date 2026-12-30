using Afterscreen.Protocol;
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

    private readonly List<string> _sent = new();

    private RemoteInputPlayer Player() => new()
    {
        // Caps Lock follows this PC's real state and is left out
        KeySink = (vk, down) => { if (vk != 0x14) _sent.Add($"{vk:X2}{(down ? '+' : '-')}"); },
    };

    private static string Alt => $"{KeyMap.VkLMenu:X2}";
    private static string Win => $"{KeyMap.VkLWin:X2}";

    [Fact]
    public void AltStillHeldWhenInputLeavesIsLetGoWithoutOpeningAMenu()
    {
        var p = Player();
        p.Play(new InputEvent.ModifiersChanged(InputModifiers.Alt));
        p.LiftAll();
        Assert.Equal(new[] { Alt + "+", "E8+", "E8-", Alt + "-" }, _sent);
    }

    [Fact]
    public void TheWindowsKeyIsMaskedToo()
    {
        var p = Player();
        p.Play(new InputEvent.ModifiersChanged(InputModifiers.Meta));
        p.LiftAll();
        Assert.Equal(new[] { Win + "+", "E8+", "E8-", Win + "-" }, _sent);
    }

    [Fact]
    public void ADeliberateAltTapIsPlayedAsItIs()
    {
        var p = Player();
        p.Play(new InputEvent.ModifiersChanged(InputModifiers.Alt));
        p.Play(new InputEvent.ModifiersChanged(0));
        p.LiftAll();
        Assert.Equal(new[] { Alt + "+", Alt + "-" }, _sent);
    }
}
