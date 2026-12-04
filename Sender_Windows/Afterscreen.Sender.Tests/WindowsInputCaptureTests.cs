using Afterscreen.Sender.Input;
using Xunit;

namespace Afterscreen.Sender.Tests;

/// <summary>The real hooks, briefly and with every event passed on untouched (no handler): they need a desktop session.</summary>
public class WindowsInputCaptureTests
{
    [Fact]
    public void LiveHooksHearAnInjectedKeyAndComeBackAfterARestart()
    {
        using var capture = new WindowsInputCapture();
        var started = capture.Start();
        if (!started) return; // no desktop (a service or a build agent): nothing to check
        Assert.True(capture.IsRunning);
        Assert.True(capture.CheckAlive(), "the hooks hear the key the check sends");

        var pin = new System.Drawing.Point(100, 100);
        capture.Pin = pin;
        Assert.True(capture.Restart());
        Assert.True(capture.IsRunning);
        Assert.Equal(pin, capture.Pin); // the held pointer stays held through a restart
        Assert.True(capture.CheckAlive());

        capture.Stop();
        Assert.False(capture.IsRunning);
        Assert.True(capture.CheckAlive()); // not running: nothing to be dead
    }
}
