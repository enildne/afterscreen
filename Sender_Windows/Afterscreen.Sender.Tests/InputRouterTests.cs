using System.Drawing;
using Xunit;
using Afterscreen.Protocol;
using Afterscreen.Sender.Input;

namespace Afterscreen.Sender.Tests;

/// <summary>
/// The Mac's InputRouterTests, ported case by case (Core/Tests/AfterscreenCoreTests/InputRouterTests.swift): the switching
/// rules (edge and hotkey detection, held keys lifted at a switch, return when the link drops) must act the same here.
/// </summary>
public class InputRouterTests
{
    private readonly List<InputEvent> _events = new();
    private readonly List<InputControl> _controls = new();
    private readonly List<PointF> _warps = new();

    private static readonly InputEdge Geometry = new(InputSide.Right, 1000, 0, 800);

    private InputRouter Router(InputSharingMode mode)
    {
        _events.Clear();
        _controls.Clear();
        _warps.Clear();
        var r = new InputRouter
        {
            Edge = Geometry,
            SendEvent = e => _events.Add(e),
            SendControl = c => _controls.Add(c),
            Warp = p => _warps.Add(p),
        };
        r.Available = true;
        r.Mode = mode;
        _controls.Clear();
        return r;
    }

    private static InputEvent Key(ushort usage, bool down, byte flags = 0, bool rep = false) => new InputEvent.Key(usage, down, flags, rep);

    private static InputEvent Move(float dx, float dy) => new InputEvent.Move(dx, dy);

    private static InputEvent Button(byte b, bool down, byte clicks = 1) => new InputEvent.Button(b, down, clicks);

    private const byte OptionDown = InputModifiers.Alt;

    private static InputControl Enter(float? y, InputControl.Reason why, byte mods = 0) => new InputControl.Enter(y, why, mods);

    [Fact]
    public void EdgePushEntersWithPositionAndSwallows()
    {
        var r = Router(InputSharingMode.Edge);
        Assert.Equal(InputRouter.Verdict.Pass, r.Handle(Move(5, 0), new PointF(500, 100)));
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Move(5, 0), new PointF(999, 200)));
        Assert.Equal(InputRouter.Place.Remote, r.Where);
        Assert.Equal(new[] { Enter(0.25f, InputControl.Reason.Edge) }, _controls.ToArray());
    }

    [Fact]
    public void EdgeIgnoresLeftwardDraggingAndOtherEdges()
    {
        var r = Router(InputSharingMode.Edge);
        Assert.Equal(InputRouter.Verdict.Pass, r.Handle(Move(-5, 0), new PointF(999, 200)));
        Assert.Equal(InputRouter.Verdict.Pass, r.Handle(Move(5, 0), new PointF(999, 900)));
        r.Handle(Button(0, true), PointF.Empty);
        Assert.Equal(InputRouter.Verdict.Pass, r.Handle(Move(5, 0), new PointF(999, 200))); // a drag stays on this PC
        Assert.Equal(InputRouter.Place.Local, r.Where);
    }

    [Fact]
    public void HotkeyWorksInEveryModeButOff()
    {
        var edge = Router(InputSharingMode.Edge);
        Assert.Equal(InputRouter.Verdict.Swallow, edge.Handle(Key(0x1D, true, OptionDown), PointF.Empty));
        Assert.Equal(InputRouter.Place.Remote, edge.Where);
        Assert.Equal(new[] { Enter(null, InputControl.Reason.Hotkey) }, _controls.ToArray());

        var off = Router(InputSharingMode.Off);
        Assert.Equal(InputRouter.Verdict.Pass, off.Handle(Key(0x1D, true, OptionDown), PointF.Empty));
        Assert.Equal(InputRouter.Place.Local, off.Where);

        var r = Router(InputSharingMode.Hotkey);
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Key(0x1D, true, OptionDown), PointF.Empty));
        Assert.Equal(InputRouter.Place.Remote, r.Where);
        Assert.Equal(new[] { Enter(null, InputControl.Reason.Hotkey) }, _controls.ToArray());
    }

    [Fact]
    public void HotkeyOnlyNeverSwitchesByTheEdge()
    {
        var r = Router(InputSharingMode.HotkeyOnly);
        Assert.Equal(InputRouter.Verdict.Pass, r.Handle(Move(5, 0), new PointF(999.5f, 400)));
        Assert.Equal(InputRouter.Place.Local, r.Where);
        Assert.Empty(_controls);
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Key(0x1D, true, OptionDown), PointF.Empty));
        Assert.Equal(InputRouter.Place.Remote, r.Where); // the hotkey still goes
        Assert.Equal(3, InputSharingMode.HotkeyOnly.Wire());
    }

    [Fact]
    public void FullScreenEdgeAddsTheRightOrLeftEdgeOnlyWhenOnAndFullScreen()
    {
        static (InputSharingMode, InputSide) Resolve(InputSharingMode m, bool full, bool on, InputSide side = InputSide.Left) =>
            InputSharingModeExtensions.Resolve(m, InputSide.Bottom, full, on, side);
        foreach (var m in new[] { InputSharingMode.HotkeyOnly, InputSharingMode.Hotkey, InputSharingMode.Edge })
        {
            Assert.Equal((InputSharingMode.Edge, InputSide.Left), Resolve(m, true, true));
            Assert.Equal((m, InputSide.Bottom), Resolve(m, false, true)); // a window keeps the chosen mode
            Assert.Equal((m, InputSide.Bottom), Resolve(m, true, false)); // the option is off
        }
        Assert.Equal((InputSharingMode.Off, InputSide.Bottom), Resolve(InputSharingMode.Off, true, true)); // off disables everything
        Assert.Equal((InputSharingMode.Edge, InputSide.Right), Resolve(InputSharingMode.Hotkey, true, true, InputSide.Top)); // only right or left
    }

    [Fact]
    public void HotkeyIgnoresOtherModifiersAndRepeat()
    {
        var r = Router(InputSharingMode.Hotkey);
        Assert.Equal(InputRouter.Verdict.Pass, r.Handle(Key(0x1D, true, (byte)(OptionDown | InputModifiers.Shift)), PointF.Empty));
        Assert.Equal(InputRouter.Verdict.Pass, r.Handle(Key(0x1D, true, 0), PointF.Empty));
        Assert.Equal(InputRouter.Place.Local, r.Where);
    }

    [Fact]
    public void KeysForwardedWithoutTheHotkeyModifierAndHeldKeysReleased()
    {
        var r = Router(InputSharingMode.Hotkey);
        r.Handle(new InputEvent.ModifiersChanged(OptionDown), PointF.Empty);
        r.Handle(Key(0x1D, true, OptionDown), PointF.Empty);
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Key(0x1D, false, OptionDown), PointF.Empty)); // the hotkey's own up stays here
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Key(4, true, OptionDown), PointF.Empty));
        Assert.Equal(new InputEvent[] { new InputEvent.Key(4, true, 0, false) }, _events.ToArray()); // Alt, held for the hotkey, is hidden until released
        // Alt let go, pressed again: now it counts
        r.Handle(new InputEvent.ModifiersChanged(0), PointF.Empty);
        r.Handle(new InputEvent.ModifiersChanged(OptionDown), PointF.Empty);
        Assert.Equal(new InputEvent.ModifiersChanged(OptionDown), _events[^1]);
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Key(4, false), PointF.Empty));
    }

    [Fact]
    public void KeyHeldBeforeTheSwitchHasItsUpHere()
    {
        var r = Router(InputSharingMode.Hotkey);
        r.Handle(Key(0x0B, true, InputModifiers.Shift), PointF.Empty);
        r.Handle(Key(0x1D, true, OptionDown), PointF.Empty);
        Assert.Equal(InputRouter.Verdict.Pass, r.Handle(Key(0x0B, false), PointF.Empty));
        Assert.Empty(_events);
    }

    [Fact]
    public void ReceiverLeaveReturnsAndPlacesThePointer()
    {
        var r = Router(InputSharingMode.Edge);
        r.Handle(Move(5, 0), new PointF(999, 200));
        r.Handle(Key(4, true), PointF.Empty);
        r.Handle(Button(0, true), PointF.Empty);
        r.Receive(new InputControl.Leave(0.5f, InputControl.Reason.Edge));
        Assert.Equal(InputRouter.Place.Local, r.Where);
        Assert.Single(_warps);
        Assert.Equal(998, _warps[0].X);
        Assert.Equal(399.5f, _warps[0].Y, 0.01f);
        Assert.DoesNotContain(new InputControl.Release(), _controls); // the receiver ended it: it lifted its own
        // Ups of what the receiver held are not for this PC
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Key(4, false), PointF.Empty));
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Button(0, false), PointF.Empty));
        Assert.Equal(InputRouter.Verdict.Pass, r.Handle(Key(4, false), PointF.Empty));
    }

    [Fact]
    public void HotkeyBringsInputBackAndReleases()
    {
        var r = Router(InputSharingMode.Hotkey);
        r.Handle(Key(0x1D, true, OptionDown), PointF.Empty);
        r.Handle(Key(0x1D, false, OptionDown), PointF.Empty);
        r.Handle(Key(4, true), PointF.Empty);
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Key(0x1D, true, OptionDown), PointF.Empty));
        Assert.Equal(InputRouter.Place.Local, r.Where);
        Assert.Equal(new InputControl.Release(), _controls[^1]);
        Assert.Empty(_warps);
    }

    [Fact]
    public void EdgeModeAlsoReturnsByHotkey()
    {
        var r = Router(InputSharingMode.Edge);
        r.Handle(Move(5, 0), new PointF(999, 200));
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Key(0x1D, true, OptionDown), PointF.Empty));
        Assert.Equal(InputRouter.Place.Local, r.Where);
        Assert.Equal(new InputControl.Release(), _controls[^1]);
    }

    [Fact]
    public void LosingTheChannelOrTurningOffReturns()
    {
        var r = Router(InputSharingMode.Edge);
        r.Handle(Move(5, 0), new PointF(999, 200));
        r.Available = false;
        Assert.Equal(InputRouter.Place.Local, r.Where);
        Assert.DoesNotContain(new InputControl.Release(), _controls); // no channel to tell
        r.Available = true;
        r.Handle(Move(5, 0), new PointF(999, 200));
        r.Mode = InputSharingMode.Off;
        Assert.Equal(InputRouter.Place.Local, r.Where);
        Assert.Equal(new InputControl.Mode(0, InputSide.Right), _controls[^1]);
        Assert.Contains(new InputControl.Release(), _controls);
    }

    [Fact]
    public void OffAndUnavailablePassEverything()
    {
        var off = Router(InputSharingMode.Off);
        Assert.Equal(InputRouter.Verdict.Pass, off.Handle(Move(5, 0), new PointF(999, 200)));
        var r = Router(InputSharingMode.Edge);
        r.Available = false;
        Assert.Equal(InputRouter.Verdict.Pass, r.Handle(Move(5, 0), new PointF(999, 200)));
    }

    [Fact]
    public void KeepaliveOnlyWhileRemote()
    {
        var r = Router(InputSharingMode.Edge);
        r.Tick();
        Assert.Empty(_controls);
        r.Handle(Move(5, 0), new PointF(999, 200));
        r.Tick();
        Assert.Equal(new InputControl.Keepalive(), _controls[^1]);
    }

    [Fact]
    public void MouseAndScrollForwardedWhileRemote()
    {
        var r = Router(InputSharingMode.Hotkey);
        r.Handle(Key(0x1D, true, OptionDown), PointF.Empty);
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Move(2, -1), PointF.Empty));
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(new InputEvent.Scroll(0, 3, true), PointF.Empty));
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Button(1, true), PointF.Empty));
        Assert.Equal(new InputEvent[] { Move(2, -1), new InputEvent.Scroll(0, 3, true), Button(1, true) }, _events.ToArray());
    }

    [Fact]
    public void EdgeGeometryPerSide()
    {
        var a = new RectangleF(0, 0, 1000, 800);
        var b = new RectangleF(1000, 0, 600, 800);
        var none = Array.Empty<RectangleF>();
        // Physical screens only: a virtual display off to the left does not matter at the right
        Assert.Equal(1000, InputEdge.At(InputSide.Right, new[] { a }, new[] { new RectangleF(-500, 0, 500, 800) })?.Line);
        // A virtual display past the physical edge blocks it: the outer edge counts
        Assert.Equal(1600, InputEdge.At(InputSide.Right, new[] { a }, new[] { b })?.Line);
        Assert.Equal(1600, InputEdge.At(InputSide.Right, none, new[] { b })?.Line);
        Assert.Null(InputEdge.At(InputSide.Right, none, none));
        var g = InputEdge.At(InputSide.Right, new[] { a, new RectangleF(1000, 100, 500, 400) }, none);
        Assert.Equal(100, g?.Start);
        Assert.Equal(400, g?.Length);
        // Left, with a virtual display on that side
        Assert.Equal(-500, InputEdge.At(InputSide.Left, new[] { a }, new[] { new RectangleF(-500, 0, 500, 800) })?.Line);
        Assert.Equal(0, InputEdge.At(InputSide.Left, new[] { a }, new[] { b })?.Line);
        // Top and bottom run across
        var above = new RectangleF(200, -600, 800, 600);
        var t = InputEdge.At(InputSide.Top, new[] { a, above }, none);
        Assert.Equal(-600, t?.Line);
        Assert.Equal(200, t?.Start);
        Assert.Equal(800, t?.Length);
        Assert.Equal(1100, InputEdge.At(InputSide.Bottom, new[] { a }, new[] { new RectangleF(0, 800, 1000, 300) })?.Line);
        Assert.Equal(800, InputEdge.At(InputSide.Bottom, new[] { a }, none)?.Line);
    }

    private static InputEdge EdgeOn(InputSide s) =>
        new(s, s is InputSide.Right or InputSide.Bottom ? 1000 : 0, 0, 1000);

    [Fact]
    public void PushingPerSideAndDiagonals()
    {
        var right = EdgeOn(InputSide.Right);
        var left = EdgeOn(InputSide.Left);
        var top = EdgeOn(InputSide.Top);
        var bottom = EdgeOn(InputSide.Bottom);
        Assert.True(right.IsPushing(new PointF(999, 500), 4, 0));
        Assert.False(right.IsPushing(new PointF(999, 500), -4, 0));
        Assert.False(right.IsPushing(new PointF(900, 500), 4, 0)); // not at the edge
        Assert.True(left.IsPushing(new PointF(0, 500), -4, 0));
        Assert.False(left.IsPushing(new PointF(0, 500), 4, 0));
        Assert.True(top.IsPushing(new PointF(500, 0), 0, -4));
        Assert.False(top.IsPushing(new PointF(500, 0), 0, 4));
        Assert.True(bottom.IsPushing(new PointF(500, 999), 0, 4));
        Assert.False(bottom.IsPushing(new PointF(500, 999), 0, -4));
        // Diagonals: only the outward part counts, the other part does not matter
        Assert.True(right.IsPushing(new PointF(999, 500), 4, -9));
        Assert.True(top.IsPushing(new PointF(500, 0), 9, -1));
        Assert.False(top.IsPushing(new PointF(500, 0), -9, 0)); // sliding along the edge
        Assert.False(bottom.IsPushing(new PointF(500, 999), 9, 0));
        // Corners: the corner point belongs to both edges, but only the chosen side counts
        Assert.True(right.IsPushing(new PointF(999, 0), 3, -3));
        Assert.True(right.IsPushing(new PointF(999, 999), 3, 3));
        Assert.False(right.IsPushing(new PointF(999, 1000), 3, 3)); // past the end of the edge
        Assert.False(right.IsPushing(new PointF(999, -1), 3, 0));
        Assert.False(top.IsPushing(new PointF(999, 0), 3, 0)); // right-hand corner, pushing right
        Assert.True(top.IsPushing(new PointF(999, 0), 3, -3));
    }

    [Fact]
    public void FractionAndPointPerSide()
    {
        var h = new InputEdge(InputSide.Right, 1000, 100, 400);
        Assert.Equal(0.5f, h.Fraction(new PointF(999, 300)), 0.001f);
        Assert.Equal(1f, h.Fraction(new PointF(999, 9000)));
        var t = new InputEdge(InputSide.Top, 0, 200, 800);
        Assert.Equal(0.5f, t.Fraction(new PointF(600, 0)), 0.001f);
        Assert.Equal(new PointF(200, 2), t.Point(0));
        Assert.Equal(new PointF(999, 798), new InputEdge(InputSide.Bottom, 800, 0, 1000).Point(1));
        Assert.Equal(2f, new InputEdge(InputSide.Left, 0, 0, 800).Point(0.5f).X);
        var sides = new[] { InputSide.Right, InputSide.Left, InputSide.Top, InputSide.Bottom };
        Assert.Equal(sides, sides.Select(s => s.Opposite().Opposite()));
        // across for the sides, the same edge for top and bottom
        Assert.Equal(new[] { InputSide.Left, InputSide.Right, InputSide.Top, InputSide.Bottom }, sides.Select(s => s.Arrival()));
    }

    [Fact]
    public void RouterUsesOnlyTheChosenSide()
    {
        var r = Router(InputSharingMode.Edge);
        r.Edge = new InputEdge(InputSide.Top, 0, 0, 1000);
        // The router's side is still right: a push on the top edge does nothing
        Assert.Equal(InputRouter.Verdict.Pass, r.Handle(Move(0, -5), new PointF(500, 0)));
        r.Side = InputSide.Top;
        Assert.Equal(new InputControl.Mode(1, InputSide.Top), _controls[^1]);
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Move(0, -5), new PointF(250, 0)));
        Assert.Equal(Enter(0.25f, InputControl.Reason.Edge), _controls[^1]);
    }

    [Fact]
    public void ChangingTheSideWhileRemoteReturns()
    {
        var r = Router(InputSharingMode.Edge);
        r.Handle(Move(5, 0), new PointF(999, 200));
        Assert.Equal(InputRouter.Place.Remote, r.Where);
        r.Side = InputSide.Left;
        Assert.Equal(InputRouter.Place.Local, r.Where);
        Assert.Contains(new InputControl.Release(), _controls);
        Assert.Equal(new InputControl.Mode(1, InputSide.Left), _controls[^1]);
    }

    [Fact]
    public void UnnamedKeyIsHeldBackOnlyWhileRemote()
    {
        var r = Router(InputSharingMode.Hotkey);
        Assert.Equal(InputRouter.Verdict.Pass, r.Handle(Key(0, true), PointF.Empty));
        r.Handle(Key(0x1D, true, OptionDown), PointF.Empty);
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Key(0, true), PointF.Empty));
        Assert.Empty(_events); // nothing to send for it
    }

    [Fact]
    public void CapsLockIsNotHidden()
    {
        var r = Router(InputSharingMode.Hotkey);
        var caps = (byte)(OptionDown | InputModifiers.CapsLock);
        r.Handle(new InputEvent.ModifiersChanged(caps), PointF.Empty);
        r.Handle(Key(0x1D, true, caps), PointF.Empty);
        r.Handle(Key(4, true, caps), PointF.Empty);
        Assert.Equal(new InputEvent[] { new InputEvent.Key(4, true, InputModifiers.CapsLock, false) }, _events.ToArray());
    }

    [Fact]
    public void HotkeyLabelAndClamping()
    {
        Assert.Equal("Alt+Z", InputHotkey.Standard.Label);
        Assert.Equal("Shift+Win+A", new InputHotkey(4, (byte)(InputModifiers.Meta | InputModifiers.Shift | InputModifiers.CapsLock)).Label);
        Assert.Equal(799f, Geometry.Point(2).Y);
    }

    [Fact]
    public void RepeatOfAKeyHeldBeforeTheSwitchIsHeldBackAndItsUpPasses()
    {
        var r = Router(InputSharingMode.Hotkey);
        r.Handle(Key(0x1D, true, OptionDown), PointF.Empty);
        Assert.Equal(InputRouter.Place.Remote, r.Where);
        // 'A' was down on this PC before the switch and repeats on
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Key(4, true, rep: true), PointF.Empty));
        Assert.Empty(_events); // the receiver never sees it
        Assert.Equal(InputRouter.Verdict.Pass, r.Handle(Key(4, false), PointF.Empty)); // its up reaches the app that saw the down
    }

    [Fact]
    public void SilentReceiverGivesInputBack()
    {
        var r = Router(InputSharingMode.Hotkey);
        r.Handle(Key(0x1D, true, OptionDown), PointF.Empty);
        for (var i = 0; i < 4; i++) r.Tick();
        Assert.Equal(InputRouter.Place.Remote, r.Where);
        r.Receive(new InputControl.Keepalive());
        for (var i = 0; i < 4; i++) r.Tick();
        Assert.Equal(InputRouter.Place.Remote, r.Where); // an answer starts the count again
        r.Tick();
        Assert.Equal(InputRouter.Place.Local, r.Where);
        Assert.Equal(new InputControl.Release(), _controls[^1]);
    }

    [Fact]
    public void RefusedEnterRestsTheEdge()
    {
        var r = Router(InputSharingMode.Edge);
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Move(5, 0), new PointF(999, 200)));
        r.Receive(new InputControl.Leave(null, InputControl.Reason.Timeout));
        Assert.Equal(InputRouter.Place.Local, r.Where);
        Assert.Equal(InputRouter.Verdict.Pass, r.Handle(Move(5, 0), new PointF(999, 200))); // no trying again at once
        for (var i = 0; i < InputRouter.RefusalPause; i++) r.Tick();
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Move(5, 0), new PointF(999, 200)));
    }

    [Fact]
    public void ALateTimeoutLeaveDoesNotRestTheEdge()
    {
        var r = Router(InputSharingMode.Edge);
        r.Handle(Move(5, 0), new PointF(999, 200));
        r.Tick(); r.Tick(); r.Tick();
        r.Receive(new InputControl.Keepalive());
        r.Receive(new InputControl.Leave(null, InputControl.Reason.Timeout));
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Move(5, 0), new PointF(999, 200)));
    }

    [Fact]
    public void ForgottenPressesFreeTheEdge()
    {
        var r = Router(InputSharingMode.Edge);
        r.Handle(Button(0, true), PointF.Empty);
        Assert.Equal(InputRouter.Verdict.Pass, r.Handle(Move(5, 0), new PointF(999, 200)));
        r.ForgetLocalPresses();
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Move(5, 0), new PointF(999, 200)));
    }

    [Fact]
    public void ScreensStackedAlongAnEdgeMakeOne()
    {
        var a = new RectangleF(0, 0, 1000, 800);
        var b = new RectangleF(0, 800, 1000, 600);
        var g = InputEdge.At(InputSide.Left, new[] { a, b }, Array.Empty<RectangleF>());
        Assert.Equal(0, g?.Start);
        Assert.Equal(1400, g?.Length);
        Assert.True(g?.IsPushing(new PointF(0, 1000), -3, 0) ?? false);
    }

    [Fact]
    public void ComingBackByAClickOrHotkeyDoesNotGoOutAgainFromTheEdge()
    {
        var r = Router(InputSharingMode.Edge);
        var atEdge = new PointF(999, 200);
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Move(5, 0), atEdge));
        Assert.Equal(InputRouter.Place.Remote, r.Where);
        // A click on the receiver's window, or its hotkey, brings input back with no position
        r.Receive(new InputControl.Leave(null, InputControl.Reason.Click));
        Assert.Equal(InputRouter.Place.Local, r.Where);
        _controls.Clear();
        Assert.Equal(InputRouter.Verdict.Pass, r.Handle(Move(1, 0), atEdge)); // the pointer still sits at the edge
        Assert.Equal(InputRouter.Place.Local, r.Where);
        Assert.Empty(_controls);
        // Moved inward, it is armed again
        Assert.Equal(InputRouter.Verdict.Pass, r.Handle(Move(-30, 0), new PointF(960, 200)));
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Move(40, 0), new PointF(999, 200)));
        Assert.Equal(InputRouter.Place.Remote, r.Where);
    }

    [Fact]
    public void AClickReturnPutsThePointerWhereTheClickWasOnTheStream()
    {
        var r = Router(InputSharingMode.Hotkey);
        r.StreamArea = () => new RectangleF(100, 50, 1000, 600);
        r.Handle(Key(0x1D, true, OptionDown), PointF.Empty);
        _warps.Clear();
        r.Receive(new InputControl.Leave(null, InputControl.Reason.Click));
        r.Receive(new InputControl.Position(0.5f, 0.25f));
        Assert.Equal(new[] { new PointF(600, 200) }, _warps.ToArray());
        // Hub / another position while Local: warp again (no _positionWait gate)
        r.Receive(new InputControl.Position(0, 0));
        Assert.Equal(new[] { new PointF(600, 200), new PointF(100, 50) }, _warps.ToArray());
    }

    [Fact]
    public void PositionAndKeepaliveWhileLocalAreIgnoredWhenNotSharing()
    {
        var r = Router(InputSharingMode.Hotkey);
        r.StreamArea = () => new RectangleF(0, 0, 1000, 600);
        // Keepalive while Local: no effect, no controls sent
        r.Receive(new InputControl.Keepalive());
        Assert.Empty(_controls);
        r.Available = false;
        r.Receive(new InputControl.Position(0.5f, 0.5f));
        Assert.Empty(_warps);
        r.Available = true;
        r.Receive(new InputControl.Position(0.5f, 0.5f));
        Assert.Single(_warps);
        r.Mode = InputSharingMode.Off;
        _warps.Clear();
        r.Receive(new InputControl.Position(0.5f, 0.5f));
        Assert.Empty(_warps);
    }

    [Fact]
    public void TheHotkeySendsTheStreamedPositionOfThePointer()
    {
        var r = Router(InputSharingMode.Hotkey);
        r.StreamArea = () => new RectangleF(100, 50, 1000, 600);
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Key(0x1D, true, OptionDown), new PointF(600, 200)));
        Assert.Equal(new InputControl[] { Enter(null, InputControl.Reason.Hotkey), new InputControl.Position(0.5f, 0.25f) }, _controls.ToArray());
        // Off the streamed display: no position
        var r2 = Router(InputSharingMode.Hotkey);
        r2.StreamArea = () => new RectangleF(100, 50, 1000, 600);
        r2.Handle(Key(0x1D, true, OptionDown), new PointF(50, 20));
        Assert.Equal(new InputControl[] { Enter(null, InputControl.Reason.Hotkey) }, _controls.ToArray());
    }

    [Fact]
    public void AHotkeyReturnWarpsToPositionAndIgnoresPositionWhileRemote()
    {
        var r = Router(InputSharingMode.Hotkey);
        r.StreamArea = () => new RectangleF(0, 0, 1000, 600);
        r.Handle(Key(0x1D, true, OptionDown), PointF.Empty);
        r.Handle(Key(0x1D, false, OptionDown), PointF.Empty);
        r.Handle(Key(0x1D, true, OptionDown), PointF.Empty);
        Assert.Equal(InputRouter.Place.Local, r.Where);
        _warps.Clear();
        r.Receive(new InputControl.Position(0.5f, 0.5f));
        Assert.Equal(new[] { new PointF(500, 300) }, _warps.ToArray());
        // Still Local: another position warps (hub route), even after the wait ticks
        _warps.Clear();
        r.Tick(); r.Tick(); r.Tick();
        r.Receive(new InputControl.Position(0.1f, 0.1f));
        Assert.Equal(new[] { new PointF(100, 60) }, _warps.ToArray());
        r.Handle(Key(0x1D, false, 0), PointF.Empty);
        r.Handle(Key(0x1D, true, OptionDown), PointF.Empty);
        Assert.Equal(InputRouter.Place.Remote, r.Where);
        _warps.Clear();
        r.Receive(new InputControl.Position(0.5f, 0.5f));
        Assert.Empty(_warps); // not Local
    }

    [Fact]
    public void StreamedDisplayOwnFreeEdgeIsPreferred()
    {
        // External monitor, the streamed display, and the laptop screen side by side
        var ext = new RectangleF(-1920, 0, 1920, 1080);
        var mac = new RectangleF(1280, 0, 1440, 900);
        var streamed = new RectangleF(0, 0, 1280, 800);
        InputEdge? EdgeOf(InputSide s) => InputEdge.At(s, new[] { ext, mac }, new[] { streamed });
        // Bottom: nothing below the streamed display, so its bottom, not the monitor's
        Assert.Equal(800, EdgeOf(InputSide.Bottom)?.Line);
        Assert.Equal(0, EdgeOf(InputSide.Bottom)?.Start);
        Assert.Equal(1280, EdgeOf(InputSide.Bottom)?.Length);
        Assert.Equal(0, EdgeOf(InputSide.Top)?.Line);
        // Right and left have neighbours: the outer edge of all, as before
        Assert.Equal(2720, EdgeOf(InputSide.Right)?.Line);
        Assert.Equal(-1920, EdgeOf(InputSide.Left)?.Line);
        // Without a virtual display: the physical screens
        Assert.Equal(1080, InputEdge.At(InputSide.Bottom, new[] { ext, mac }, Array.Empty<RectangleF>())?.Line);
    }

    [Fact]
    public void ReturnedByTheBottomEdgeDoesNotGoOutAgainUntilAwayFromIt()
    {
        var r = Router(InputSharingMode.Edge);
        r.Edge = new InputEdge(InputSide.Bottom, 800, 0, 1000);
        r.Side = InputSide.Bottom;
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Move(0, 5), new PointF(500, 799)));
        r.Receive(new InputControl.Leave(0.5f, InputControl.Reason.Edge));
        Assert.Equal(InputRouter.Place.Local, r.Where);
        Assert.Equal(798f, _warps[^1].Y); // just inside the bottom edge
        Assert.Equal(500f, _warps[^1].X, 1f);
        // The push that took it back carries on
        Assert.Equal(InputRouter.Verdict.Pass, r.Handle(Move(0, 4), new PointF(500, 799)));
        Assert.Equal(InputRouter.Verdict.Pass, r.Handle(Move(0, 4), new PointF(500, 799)));
        Assert.Equal(InputRouter.Place.Local, r.Where);
        // Away from the edge, then pushing it again goes out
        Assert.Equal(InputRouter.Verdict.Pass, r.Handle(Move(0, -30), new PointF(500, 760)));
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Move(0, 40), new PointF(500, 799)));
        Assert.Equal(InputRouter.Place.Remote, r.Where);
    }

    [Fact]
    public void HotkeyWithoutAHubStillReturnsWithRelease()
    {
        var r = Router(InputSharingMode.Hotkey);
        r.Handle(Key(0x1D, true, OptionDown), new PointF(10, 10));
        r.Handle(Key(0x1D, false, OptionDown), new PointF(10, 10));
        _controls.Clear();
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Key(0x1D, true, OptionDown), new PointF(10, 10)));
        Assert.Equal(InputRouter.Place.Local, r.Where);
        Assert.Equal(new InputControl[] { new InputControl.Release() }, _controls.ToArray());
    }

    [Fact]
    public void HotkeyWhileTheReceiverRoutesOnLiftsWhatWasSentSendsCycleAndStaysRemote()
    {
        var r = Router(InputSharingMode.Hotkey);
        r.Handle(Key(0x1D, true, OptionDown), new PointF(10, 10));
        r.Handle(Key(0x04, true), new PointF(10, 10));
        r.Handle(Button(0, true), new PointF(10, 10));
        r.Receive(new InputControl.Hub(1));
        _controls.Clear();
        _events.Clear();
        r.Handle(Key(0x1D, false, OptionDown), new PointF(10, 10)); // the first press's up
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Key(0x1D, true, OptionDown), new PointF(10, 10)));
        Assert.Equal(InputRouter.Place.Remote, r.Where);
        Assert.Equal(new InputControl[] { new InputControl.Cycle() }, _controls.ToArray());
        Assert.Contains(new InputEvent.Key(0x04, false, 0, false), _events);
        Assert.Contains(new InputEvent.Button(0, false, 1), _events);
        // Their ups, still to come from the user, go nowhere
        _events.Clear();
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Key(0x04, false), new PointF(10, 10)));
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Button(0, false), new PointF(10, 10)));
        Assert.Empty(_events);
    }

    [Fact]
    public void CycleClearsTheHubSoTheNextHotkeyReturns()
    {
        var r = Router(InputSharingMode.Hotkey);
        r.Handle(Key(0x1D, true, OptionDown), new PointF(10, 10));
        r.Receive(new InputControl.Hub(1));
        r.Handle(Key(0x1D, false, OptionDown), new PointF(10, 10));
        r.Handle(Key(0x1D, true, OptionDown), new PointF(10, 10)); // cycles on
        r.Handle(Key(0x1D, false, OptionDown), new PointF(10, 10));
        _controls.Clear();
        r.Handle(Key(0x1D, true, OptionDown), new PointF(10, 10));
        Assert.Equal(InputRouter.Place.Local, r.Where);
        Assert.Equal(new InputControl[] { new InputControl.Release() }, _controls.ToArray());
    }

    [Fact]
    public void HubZeroMeansItPlaysOnTheReceiverAgain()
    {
        var r = Router(InputSharingMode.Hotkey);
        r.Handle(Key(0x1D, true, OptionDown), new PointF(10, 10));
        r.Receive(new InputControl.Hub(1));
        r.Receive(new InputControl.Hub(0));
        _controls.Clear();
        r.Handle(Key(0x1D, false, OptionDown), new PointF(10, 10));
        r.Handle(Key(0x1D, true, OptionDown), new PointF(10, 10));
        Assert.Equal(new InputControl[] { new InputControl.Release() }, _controls.ToArray());
    }

    [Fact]
    public void EnteringOrLeavingClearsTheHub()
    {
        var r = Router(InputSharingMode.Hotkey);
        r.Handle(Key(0x1D, true, OptionDown), new PointF(10, 10));
        r.Receive(new InputControl.Hub(1));
        r.Receive(new InputControl.Leave(null, InputControl.Reason.Click));
        Assert.Equal(InputRouter.Place.Local, r.Where);
        // Entering again: the hotkey returns, it does not cycle
        r.Handle(Key(0x1D, false, OptionDown), new PointF(10, 10));
        r.Handle(Key(0x1D, true, OptionDown), new PointF(10, 10));
        r.Handle(Key(0x1D, false, OptionDown), new PointF(10, 10));
        _controls.Clear();
        r.Handle(Key(0x1D, true, OptionDown), new PointF(10, 10));
        Assert.Equal(new InputControl[] { new InputControl.Release() }, _controls.ToArray());
    }

    [Fact]
    public void AHubWhileInputIsHereIsIgnored()
    {
        var r = Router(InputSharingMode.Hotkey);
        r.Receive(new InputControl.Hub(1));
        r.Handle(Key(0x1D, true, OptionDown), new PointF(10, 10)); // enters
        r.Handle(Key(0x1D, false, OptionDown), new PointF(10, 10));
        _controls.Clear();
        r.Handle(Key(0x1D, true, OptionDown), new PointF(10, 10));
        Assert.Equal(new InputControl[] { new InputControl.Release() }, _controls.ToArray());
    }

    [Fact]
    public void HotkeyReturnLeavesTheEdgeArmed()
    {
        var r = Router(InputSharingMode.Edge);
        r.Handle(Move(5, 0), new PointF(999, 200));
        r.ReturnToLocal(notify: true);
        Assert.Equal(InputRouter.Verdict.Swallow, r.Handle(Move(5, 0), new PointF(999, 200)));
    }
}
