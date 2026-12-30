using System.Drawing;
using Afterscreen.Protocol;
using Afterscreen.Sender.Input;
using Afterscreen.Sender.Session;
using Afterscreen.Sender.Testing;
using Afterscreen.Transport;
using Xunit;

namespace Afterscreen.Sender.Tests;

/// <summary>
/// Input sharing end to end against the FakeReceiver, which checks what a Mac receiver checks: the cursor channel's proof, the
/// channel key, every message's counter and tag. The hooks are replaced by a fake capture; no real input is touched.
/// </summary>
public class InputSessionTests
{
    private sealed class FakeCapture : IInputCapturing
    {
        public Func<InputEvent, PointF, InputRouter.Verdict>? Handler { get; set; }

        public Action? OnDisabled { get; set; }

        public bool IsRunning { get; private set; }

        public bool Start() => IsRunning = true;

        public void Stop() => IsRunning = false;

        public void Dispose() { }

        public InputRouter.Verdict Emit(InputEvent e, PointF at = default) => Handler!(e, at);
    }

    private static async Task<bool> WaitFor(Func<bool> condition, int ms = 15000)
    {
        for (var i = 0; i < ms / 20 && !condition(); i++) await Task.Delay(20);
        return condition();
    }

    /// <summary>A main connection the fake admits, and the welcome it answered with.</summary>
    private static async Task<(Connection Main, Welcome Welcome)> Admit(FakeReceiver fake)
    {
        var welcome = new TaskCompletionSource<Welcome>(TaskCreationOptions.RunContinuationsAsynchronously);
        var main = await Connection.ConnectAsync("127.0.0.1", fake.Port, TimeSpan.FromSeconds(20));
        main.OnMessage = m =>
        {
            if (m.Type == MessageType.Welcome) welcome.TrySetResult(JsonWire.Decode<Welcome>(m.Payload));
        };
        main.Start();
        main.Send(JsonWire.Message(MessageType.Hello, new Hello
        {
            ProtocolVersion = AfterscreenProtocol.Version,
            Name = "t",
            SenderID = "input-test",
        }));
        return (main, await welcome.Task.WaitAsync(TimeSpan.FromSeconds(20)));
    }

    private static Connection OpenChannel(FakeReceiver fake, ChannelHello hello, Action<Message>? onMessage = null)
    {
        var c = Connection.ConnectAsync("127.0.0.1", fake.Port, TimeSpan.FromSeconds(20)).GetAwaiter().GetResult();
        c.Send(new Message(MessageType.CursorChannel, 0, hello.Encode()));
        c.OnMessage = m => onMessage?.Invoke(m);
        c.Start();
        return c;
    }

    [Fact]
    public void OnlyAClipboardFromTheReceiverWithARightSealIsTaken()
    {
        var key = new byte[32];
        using var session = new InputSession(InputSharingMode.Off, InputHotkey.Standard, InputSide.Right, 0, receiverPlays: false, () => null, new FakeCapture());
        var taken = new List<byte[]>();
        session.OnClipboard = taken.Add;
        session.Key = key;
        var sealer = new InputAuth.Sealer(key, InputAuth.Direction.ReceiverToSender);
        var good = sealer.Seal(MessageType.Clipboard, new byte[] { (byte)'a' })!;
        session.Receive(new Message(MessageType.Clipboard, 0, good));
        session.Receive(new Message(MessageType.Clipboard, 0, good));   // replayed
        var reflected = new InputAuth.Sealer(key, InputAuth.Direction.SenderToReceiver).Seal(MessageType.Clipboard, new byte[] { (byte)'b' })!;
        session.Receive(new Message(MessageType.Clipboard, 0, reflected));
        Assert.Equal(new byte[] { (byte)'a' }, Assert.Single(taken));
    }

    [Fact]
    public void ChannelHelloProvesWithTheHandoverSecretOnlyWhenThereIsOneToProveWith()
    {
        var token = Pairing.Nonce();
        var store = new MemoryPairingStore();
        // Open admission (a cable): no pairing key, the token-only secret
        var open = new Welcome { HandoverToken = token, ChannelToken = 7 };
        var h = SenderSession.ChannelHelloFor(open, store, 7, out var key);
        Assert.Equal(7u, h.Token);
        Assert.Equal(InputAuth.ProofLength, h.Proof!.Length);
        Assert.Equal(InputAuth.NonceLength, h.SenderNonce!.Length);
        var secret = Handover.Secret(null, token);
        Assert.Equal(InputAuth.ChannelProof(secret, 7, h.SenderNonce), h.Proof);
        Assert.Equal(InputAuth.ChannelKey(secret, h.SenderNonce), key);

        // A fresh nonce for every channel
        SenderSession.ChannelHelloFor(open, store, 7, out var key2);
        Assert.NotEqual(key, key2);

        // Asked for a code but no key kept: a plain channel (cursor and sound only)
        var unpaired = new Welcome { HandoverToken = token, ChannelToken = 7, ReceiverID = "r1", Auth = new AuthChallenge { Mode = AuthMode.pair } };
        var plain = SenderSession.ChannelHelloFor(unpaired, store, 7, out var noKey);
        Assert.Null(plain.Proof);
        Assert.Null(noKey);
        Assert.Equal(new byte[] { 7, 0, 0, 0 }, plain.Encode());

        // Paired: the pairing key makes the secret
        var pairingKey = Pairing.Nonce();
        store.Save(pairingKey, "r1", "receiver");
        var paired = SenderSession.ChannelHelloFor(unpaired, store, 7, out var pairedKey);
        Assert.Equal(InputAuth.ChannelProof(Handover.Secret(pairingKey, token), 7, paired.SenderNonce!), paired.Proof);
        Assert.NotNull(pairedKey);

        // An old receiver with no handover token: nothing to prove
        Assert.Null(SenderSession.ChannelHelloFor(new Welcome(), store, 7, out _).Proof);
    }

    [Fact]
    public async Task SignedInputReachesTheReceiverInOrderAndKeepaliveIsAnswered()
    {
        using var fake = new FakeReceiver { OpenAdmission = true, OffersInput = true };
        fake.Start();
        var (main, welcome) = await Admit(fake);
        using var _ = main;
        Assert.True(welcome.InputInjection);

        var hello = SenderSession.ChannelHelloFor(welcome, new MemoryPairingStore(), welcome.ChannelToken, out var key);
        var capture = new FakeCapture();
        using var session = new InputSession(InputSharingMode.Hotkey, InputHotkey.Standard, InputSide.Right, 0, receiverPlays: true, () => null, capture);
        using var channel = OpenChannel(fake, hello, session.Receive);
        session.Key = key;
        session.Link = channel;
        session.Start();

        Assert.True(await WaitFor(() => fake.ChannelProofs == 1), "the proof was accepted");
        Assert.True(await WaitFor(() => fake.InputControls.Contains(new InputControl.Mode(2, InputSide.Right, InputOptionFlags.Pointer))), "the mode was announced");

        // The hotkey (Alt+Z) is swallowed and enters; then keys, a move and a click go over; the modifier of the hotkey is hidden
        Assert.Equal(InputRouter.Verdict.Pass, capture.Emit(new InputEvent.ModifiersChanged(InputModifiers.Alt)));
        Assert.Equal(InputRouter.Verdict.Swallow, capture.Emit(new InputEvent.Key(0x1D, true, InputModifiers.Alt, false)));
        Assert.Equal(InputRouter.Verdict.Swallow, capture.Emit(new InputEvent.Key(0x1D, false, InputModifiers.Alt, false)));
        Assert.Equal(InputRouter.Verdict.Swallow, capture.Emit(new InputEvent.Key(4, true, InputModifiers.Alt, false)));
        Assert.Equal(InputRouter.Verdict.Swallow, capture.Emit(new InputEvent.Move(3, -2)));
        Assert.Equal(InputRouter.Verdict.Swallow, capture.Emit(new InputEvent.Button(0, true, 1)));
        Assert.True(await WaitFor(() => fake.InputEvents.Count >= 3));
        Assert.Equal(new InputControl.Enter(null, InputControl.Reason.Hotkey, 0), fake.InputControls.First(c => c is InputControl.Enter));
        Assert.Equal(new InputEvent[]
        {
            new InputEvent.Key(4, true, 0, false),
            new InputEvent.Move(3, -2),
            new InputEvent.Button(0, true, 1),
        }, fake.InputEvents.ToArray());

        // Once a second while the receiver has input, and each one is answered with a signed one that opens here
        Assert.True(await WaitFor(() => fake.InputControls.Any(c => c is InputControl.Keepalive), 3000), "a keepalive");
        Assert.Equal(0, fake.InputDropped);
        Assert.Equal(0, fake.ChannelProofFailures);

        // The hotkey brings input back: the receiver is told to lift everything
        Assert.Equal(InputRouter.Verdict.Swallow, capture.Emit(new InputEvent.Key(0x1D, true, InputModifiers.Alt, false)));
        Assert.True(await WaitFor(() => fake.InputControls.Contains(new InputControl.Release())));
    }

    [Fact]
    public async Task InputWithoutAProvenChannelOrWithAWrongTagIsDropped()
    {
        using var fake = new FakeReceiver { OpenAdmission = true, OffersInput = true };
        fake.Start();
        var (main, welcome) = await Admit(fake);
        using var _ = main;

        // A plain channel (no proof): cursor and sound only, so input on it is dropped
        using var plain = OpenChannel(fake, new ChannelHello(welcome.ChannelToken));
        var anyKey = Pairing.Nonce();
        var forged = new InputAuth.Sealer(anyKey, InputAuth.Direction.SenderToReceiver);
        plain.Send(new Message(MessageType.InputEvent, 0, forged.Seal(MessageType.InputEvent, InputWire.Encode(new InputEvent.Move(1, 1)))!));
        Assert.True(await WaitFor(() => fake.InputDropped == 1));
        Assert.Empty(fake.InputEvents);

        // A proven channel: a message under another key, a tampered tag and a replay are dropped; the right one opens
        var hello = SenderSession.ChannelHelloFor(welcome, new MemoryPairingStore(), welcome.ChannelToken, out var key);
        using var proven = OpenChannel(fake, hello);
        Assert.True(await WaitFor(() => fake.ChannelProofs == 1));
        var sealer = new InputAuth.Sealer(key!, InputAuth.Direction.SenderToReceiver);
        var payload = InputWire.Encode(new InputEvent.Move(2, 2));
        var good = sealer.Seal(MessageType.InputEvent, payload)!;
        var tampered = (byte[])good.Clone();
        tampered[^1] ^= 1;
        proven.Send(new Message(MessageType.InputEvent, 0, tampered));
        proven.Send(new Message(MessageType.InputEvent, 0, good));
        proven.Send(new Message(MessageType.InputEvent, 0, good)); // a replay
        Assert.True(await WaitFor(() => fake.InputEvents.Count == 1 && fake.InputDropped == 3));
        Assert.Equal(new InputEvent.Move(2, 2), fake.InputEvents[0]);
    }

    [Fact]
    public void ARouterThatTheReceiverDoesNotPlayForNeverHooksAnything()
    {
        var capture = new FakeCapture();
        using var session = new InputSession(InputSharingMode.Edge, InputHotkey.Standard, InputSide.Right, 0, receiverPlays: false, () => null, capture);
        session.Start();
        Assert.False(capture.IsRunning);
        Assert.Equal(InputStatus.ReceiverRefuses, session.Status);
    }

    [Fact]
    public void OffNeverHooksAnythingAndTurningItOnDoes()
    {
        var capture = new FakeCapture();
        using var session = new InputSession(InputSharingMode.Off, InputHotkey.Standard, InputSide.Right, 0, receiverPlays: true, () => null, capture);
        session.Start();
        Assert.False(capture.IsRunning);
        Assert.Equal(InputStatus.Off, session.Status);
        session.Update(InputSharingMode.Hotkey, InputHotkey.Standard, InputSide.Right, 0);
        Assert.True(capture.IsRunning);
        Assert.Equal(InputStatus.Connecting, session.Status); // no cursor channel yet
        session.Update(InputSharingMode.Off, InputHotkey.Standard, InputSide.Right, 0);
        Assert.False(capture.IsRunning);
    }

    /// <summary>A session on a proven channel, and the receiver's side of its signing.</summary>
    private sealed record Driven(FakeReceiver Fake, Connection Main, Connection Channel, InputSession Session, FakeCapture Capture,
        FakeRemote Remote, InputAuth.Sealer Sealer) : IDisposable
    {
        public void Control(InputControl c) =>
            Session.Receive(new Message(MessageType.InputControl, 0, Sealer.Seal(MessageType.InputControl, InputWire.Encode(c))!));

        public void Event(InputEvent e) =>
            Session.Receive(new Message(MessageType.InputEvent, 0, Sealer.Seal(MessageType.InputEvent, InputWire.Encode(e))!));

        public void Dispose()
        {
            Session.Dispose();
            Channel.Dispose();
            Main.Dispose();
            Fake.Dispose();
        }
    }

    private static async Task<Driven> Drive(bool accepts, RectangleF? stream = null)
    {
        var fake = new FakeReceiver { OpenAdmission = true, OffersInput = true };
        fake.Start();
        var (main, welcome) = await Admit(fake);
        var hello = SenderSession.ChannelHelloFor(welcome, new MemoryPairingStore(), welcome.ChannelToken, out var key);
        var capture = new FakeCapture();
        var remote = new FakeRemote();
        var session = new InputSession(InputSharingMode.Edge, InputHotkey.Standard, InputSide.Right, 0,
            receiverPlays: true, () => stream, capture, remote)
        {
            AcceptRemoteInput = accepts,
        };
        // The fake's own answers are not passed on: the test speaks for the receiver, with its own counter
        var channel = OpenChannel(fake, hello);
        session.Key = key;
        session.Link = channel;
        session.Start();
        Assert.True(await WaitFor(() => fake.ChannelProofs == 1 && capture.IsRunning));
        return new Driven(fake, main, channel, session, capture, remote,
            new InputAuth.Sealer(key!, InputAuth.Direction.ReceiverToSender));
    }

    private static IEnumerable<InputControl.Leave> Leaves(Driven d) => d.Fake.InputControls.OfType<InputControl.Leave>();

    [Fact]
    public async Task AnEnterIsRefusedWhenThisPcDoesNotTakeTheReceiversInput()
    {
        using var d = await Drive(accepts: false);
        d.Control(new InputControl.Enter(0.5f, InputControl.Reason.Hotkey, 0));
        Assert.True(await WaitFor(() => Leaves(d).Any()));
        Assert.Equal(new InputControl.Leave(null, InputControl.Reason.Timeout), Leaves(d).Single());
        d.Event(new InputEvent.Move(1, 1));
        Assert.Empty(d.Remote.Played);
        Assert.True(d.Capture.IsRunning);
    }

    [Fact]
    public async Task AnEnterWhileNothingCanBePlayedIsRefusedAndLaterMovesDoNotUnhook()
    {
        using var d = await Drive(accepts: true);
        d.Remote.CanPlay = false;
        d.Control(new InputControl.Enter(null, InputControl.Reason.Hotkey, 0));
        Assert.True(await WaitFor(() => Leaves(d).Any()));
        d.Event(new InputEvent.Move(1, 1));
        Assert.Empty(d.Remote.Played);
        Assert.True(d.Capture.IsRunning);
    }

    [Fact]
    public async Task AKeepaliveIsAnsweredOnlyWhileTheReceiverDrives()
    {
        using var d = await Drive(accepts: true);
        d.Session.MovePointer = _ => { };
        d.Control(new InputControl.Keepalive());
        d.Control(new InputControl.Enter(null, InputControl.Reason.Hotkey, 0));
        d.Control(new InputControl.Keepalive());
        Assert.True(await WaitFor(() => d.Fake.InputControls.Count(c => c is InputControl.Keepalive) == 1));
        d.Control(new InputControl.Release());
        d.Control(new InputControl.Keepalive());
        await Task.Delay(200);
        Assert.Equal(1, d.Fake.InputControls.Count(c => c is InputControl.Keepalive));
        Assert.Empty(Leaves(d));
    }

    [Fact]
    public async Task APushAtTheEdgeGivesTheReceiverItsInputBack()
    {
        using var d = await Drive(accepts: true);
        var at = PointF.Empty;
        d.Session.MovePointer = p => at = p;
        d.Session.PointerPosition = () => at;
        d.Control(new InputControl.Enter(0.5f, InputControl.Reason.Hotkey, 0));
        var edge = d.Session.ActiveEdge!;
        Assert.Equal(edge.Point(0.5f), at);                       // came in by the edge it leaves by
        at = new PointF(edge.Line - 1, at.Y);                     // and the pointer is at it
        for (var i = 0; i < 3; i++) d.Event(new InputEvent.Move(20, 0));
        Assert.Equal(2, d.Remote.Played.Count);                   // 12 a move at most: the third reaches 30
        Assert.Equal(1, d.Remote.LiftCount);
        Assert.True(await WaitFor(() => Leaves(d).Any()));
        var leave = Leaves(d).Single();
        Assert.Equal(InputControl.Reason.Edge, leave.Why);
        Assert.Equal(edge.Fraction(at), leave.Y!.Value, 3);
        Assert.True(d.Capture.IsRunning);
        d.Event(new InputEvent.Move(20, 0));                      // still on its way from the receiver
        Assert.Equal(2, d.Remote.Played.Count);
        Assert.True(d.Capture.IsRunning);
    }

    [Fact]
    public async Task APositionPutsThePointerOnTheStreamedMonitorOnlyWhileTheReceiverDrives()
    {
        using var d = await Drive(accepts: true, new RectangleF(100, 200, 1000, 500));
        var moved = new List<PointF>();
        d.Session.MovePointer = moved.Add;
        d.Control(new InputControl.Enter(null, InputControl.Reason.Click, 0));
        d.Control(new InputControl.Position(0.25f, 0.5f));
        Assert.Equal(new PointF(350, 450), Assert.Single(moved));
        d.Control(new InputControl.Release());
        d.Session.AcceptRemoteInput = false;
        d.Control(new InputControl.Position(0.5f, 0.5f));
        Assert.Single(moved);
    }

    [Fact]
    public async Task TheHubsInputPlaysAfterTheReceiversOwnWasSentBack()
    {
        using var d = await Drive(accepts: true);
        var now = 10_000L;
        d.Session.Now = () => now;
        var at = PointF.Empty;
        d.Session.MovePointer = p => at = p;
        d.Session.PointerPosition = () => at;
        d.Control(new InputControl.Enter(0.5f, InputControl.Reason.Hotkey, 0));
        at = new PointF(d.Session.ActiveEdge!.Line - 1, at.Y);
        for (var i = 0; i < 3; i++) d.Event(new InputEvent.Move(20, 0));
        var played = d.Remote.Played.Count;

        d.Event(new InputEvent.Button(0, true, 1));              // late: not played
        Assert.Equal(played, d.Remote.Played.Count);
        now += 1100;
        d.Event(new InputEvent.Button(0, true, 1));              // the hub sends no enter
        Assert.Equal(played + 1, d.Remote.Played.Count);
    }

    [Fact]
    public async Task APositionEndsTheWaitForLateEvents()
    {
        using var d = await Drive(accepts: true);
        d.Session.Now = () => 10_000;
        d.Remote.CanPlay = false;
        d.Control(new InputControl.Enter(null, InputControl.Reason.Hotkey, 0));
        d.Event(new InputEvent.Move(1, 1));
        Assert.Empty(d.Remote.Played);
        d.Control(new InputControl.Position(0.5f, 0.5f));
        d.Event(new InputEvent.Move(1, 1));
        Assert.Single(d.Remote.Played);
    }

    [Fact]
    public async Task AReceiverGoneQuietHoldsNothingHere()
    {
        using var d = await Drive(accepts: true);
        var now = 10_000L;
        d.Session.Now = () => now;
        d.Session.MovePointer = _ => { };
        d.Control(new InputControl.Enter(null, InputControl.Reason.Hotkey, 0));
        d.Event(new InputEvent.Button(0, true, 1));
        now += 4000;
        d.Session.OnTick();
        Assert.Equal(0, d.Remote.LiftCount);
        now += 1000;
        d.Session.OnTick();
        Assert.Equal(1, d.Remote.LiftCount);
        Assert.True(d.Capture.IsRunning);
    }

    [Fact]
    public async Task SwitchingTheReceiversInputOffWhileItDrivesSendsItBack()
    {
        using var d = await Drive(accepts: true);
        d.Session.MovePointer = _ => { };
        d.Control(new InputControl.Enter(null, InputControl.Reason.Hotkey, 0));
        d.Session.AcceptRemoteInput = false;
        Assert.True(await WaitFor(() => Leaves(d).Any()));
        Assert.Equal(new InputControl.Leave(null, InputControl.Reason.Timeout), Leaves(d).Single());
        Assert.True(d.Capture.IsRunning);
    }

    private sealed class FakeRemote : IRemoteInputPlaying
    {
        public List<InputEvent> Played { get; } = new();
        public int LiftCount { get; private set; }
        public void Play(InputEvent e) => Played.Add(e);
        public void LiftAll() => LiftCount++;
        public bool IsHoldingButton { get; set; }
        public bool CanPlay { get; set; } = true;
    }

    [Fact]
    public async Task ReceiverToSenderEventsArePlayedWhenRemoteInputIsOn()
    {
        using var fake = new FakeReceiver { OpenAdmission = true, OffersInput = true };
        fake.Start();
        var (main, welcome) = await Admit(fake);
        using var _ = main;

        var hello = SenderSession.ChannelHelloFor(welcome, new MemoryPairingStore(), welcome.ChannelToken, out var key);
        var capture = new FakeCapture();
        var remote = new FakeRemote();
        using var session = new InputSession(InputSharingMode.Hotkey, InputHotkey.Standard, InputSide.Right, 0,
            receiverPlays: true, () => null, capture, remote)
        {
            AcceptRemoteInput = true,
        };
        using var channel = OpenChannel(fake, hello, session.Receive);
        session.Key = key;
        session.Link = channel;
        session.Start();
        Assert.True(await WaitFor(() => capture.IsRunning));

        var sealer = new InputAuth.Sealer(key!, InputAuth.Direction.ReceiverToSender);
        var move = new InputEvent.Move(3, -2);
        var keyDown = new InputEvent.Key(0x04, true, 0, false);
        session.Receive(new Message(MessageType.InputEvent, 0, sealer.Seal(MessageType.InputEvent, InputWire.Encode(move))!));
        session.Receive(new Message(MessageType.InputEvent, 0, sealer.Seal(MessageType.InputEvent, InputWire.Encode(keyDown))!));
        Assert.Equal(new InputEvent[] { move, keyDown }, remote.Played.ToArray());
        // Loop prevention: local hooks stop while remote playback is active
        Assert.False(capture.IsRunning);

        session.Receive(new Message(MessageType.InputControl, 0,
            sealer.Seal(MessageType.InputControl, InputWire.Encode(new InputControl.Leave(null, InputControl.Reason.Menu)))!));
        Assert.Equal(1, remote.LiftCount);
        Assert.True(await WaitFor(() => capture.IsRunning), "hooks resume after leave");
    }

    [Fact]
    public async Task ReceiverToSenderReleaseLiftsAndDirectionOneEventIsIgnoredWhenRemoteInputIsOff()
    {
        using var fake = new FakeReceiver { OpenAdmission = true, OffersInput = true };
        fake.Start();
        var (main, welcome) = await Admit(fake);
        using var _ = main;

        var hello = SenderSession.ChannelHelloFor(welcome, new MemoryPairingStore(), welcome.ChannelToken, out var key);
        var remote = new FakeRemote();
        using var session = new InputSession(InputSharingMode.Off, InputHotkey.Standard, InputSide.Right, 0,
            receiverPlays: true, () => null, new FakeCapture(), remote);
        // AcceptRemoteInput stays false
        using var channel = OpenChannel(fake, hello, session.Receive);
        session.Key = key;
        session.Link = channel;
        session.Start();

        var sealer = new InputAuth.Sealer(key!, InputAuth.Direction.ReceiverToSender);
        session.Receive(new Message(MessageType.InputEvent, 0,
            sealer.Seal(MessageType.InputEvent, InputWire.Encode(new InputEvent.Move(1, 1)))!));
        Assert.Empty(remote.Played);

        session.AcceptRemoteInput = true;
        session.Receive(new Message(MessageType.InputEvent, 0,
            sealer.Seal(MessageType.InputEvent, InputWire.Encode(new InputEvent.Button(0, true, 1)))!));
        Assert.Single(remote.Played);
        session.Receive(new Message(MessageType.InputControl, 0,
            sealer.Seal(MessageType.InputControl, InputWire.Encode(new InputControl.Release()))!));
        Assert.Equal(1, remote.LiftCount);
    }
}
