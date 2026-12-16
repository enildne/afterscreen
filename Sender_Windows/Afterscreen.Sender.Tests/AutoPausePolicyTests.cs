using Afterscreen.Sender.Session;
using Xunit;

namespace Afterscreen.Sender.Tests;

public class AutoPausePolicyTests
{
    private static DiscoveredReceiver R(int port, string name = "iMac", params string[] addresses) =>
        new(name, "iMac", "", port, name + ".local", addresses.Length == 0 ? new[] { "169.254.1.2" } : addresses, "ID1");

    [Fact]
    public void TheSameRunStaysPaused()
    {
        var run = R(5000);
        Assert.False(AutoPausePolicy.Ended(R(5000), AutoPausePolicy.Signature(run)));
    }

    [Fact]
    public void AReceiverThatLeftTheListEndsThePause()
    {
        Assert.True(AutoPausePolicy.Ended(null, AutoPausePolicy.Signature(R(5000))));
        Assert.True(AutoPausePolicy.Ended(null, null));
    }

    [Fact]
    public void ARestartWithoutLeavingTheListEndsThePause()
    {
        var sig = AutoPausePolicy.Signature(R(5000));
        Assert.True(AutoPausePolicy.Ended(R(6000), sig));                      // new port
        Assert.True(AutoPausePolicy.Ended(R(5000, "iMac", "10.0.0.5"), sig));  // new address
        Assert.True(AutoPausePolicy.Ended(R(5000, "iMac 2"), sig));            // new name
    }

    [Fact]
    public void AddressOrderDoesNotMakeANewRun()
    {
        var a = R(5000, "iMac", "169.254.1.2", "10.0.0.5");
        var b = R(5000, "iMac", "10.0.0.5", "169.254.1.2");
        Assert.False(AutoPausePolicy.Ended(b, AutoPausePolicy.Signature(a)));
    }

    [Fact]
    public void APauseByTheUserEndsOnlyWhenTheReceiverLeaves()
    {
        Assert.False(AutoPausePolicy.Ended(R(6000), null));
    }
}
