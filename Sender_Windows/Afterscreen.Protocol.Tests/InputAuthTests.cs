using Afterscreen.Protocol;

namespace Afterscreen.Protocol.Tests;

/// <summary>The vectors are the Mac's (Core/Tests/AfterscreenCoreTests/InputAuthTests.swift), computed apart from its code.</summary>
public class InputAuthTests
{
    private static readonly byte[] Secret = Enumerable.Range(0, 32).Select(i => (byte)i).ToArray();
    private static readonly byte[] Nonce = Enumerable.Range(0xA0, 16).Select(i => (byte)i).ToArray();

    private static string Hex(byte[] d) => Convert.ToHexString(d).ToLowerInvariant();

    [Fact]
    public void FixedVectorsMatchTheMac()
    {
        Assert.Equal("9a4d5390bd4b45e32a7a69385f5235f01f6d888032b6c3829c63a88261fb50f2",
            Hex(InputAuth.ChannelProof(Secret, 0x01020304, Nonce)));
        var key = InputAuth.ChannelKey(Secret, Nonce);
        Assert.Equal("b12442b99aa1e4d25654f39ee85d41a8b0d4440403487ae417eac0c623732006", Hex(key));

        var sealer = new InputAuth.Sealer(key, InputAuth.Direction.SenderToReceiver);
        var move = InputWire.Encode(new InputEvent.Move(1, -2));
        Assert.Equal(Hex(move) + "01000000" + "120c92fa205401d314e1ce097aefe782", Hex(sealer.Seal(MessageType.InputEvent, move)!));

        // Receiver to sender: its own counter, here at 7
        var back = new InputAuth.Sealer(key, InputAuth.Direction.ReceiverToSender);
        byte[]? last = null;
        for (var i = 0; i < 7; i++) last = back.Seal(MessageType.InputControl, InputWire.Encode(new InputControl.Keepalive()));
        Assert.Equal("04" + "07000000" + "eeb97ab5f3f350ccf0d94e6dc6debca0", Hex(last!));
    }

    private static (InputAuth.Sealer, InputAuth.Opener) Pair()
    {
        var key = InputAuth.ChannelKey(Secret, Nonce);
        return (new InputAuth.Sealer(key, InputAuth.Direction.SenderToReceiver),
            new InputAuth.Opener(key, InputAuth.Direction.SenderToReceiver));
    }

    [Fact]
    public void OpensWhatWasSealed()
    {
        var (s, o) = Pair();
        var p = InputWire.Encode(new InputEvent.Key(4, true, 0, false));
        Assert.Equal(p, o.Open(MessageType.InputEvent, s.Seal(MessageType.InputEvent, p)!));
        Assert.Equal(p, o.Open(MessageType.InputEvent, s.Seal(MessageType.InputEvent, p)!));
    }

    [Fact]
    public void RefusesReplayOldOrderAlteredAndWrongKind()
    {
        var (s, o) = Pair();
        var p = InputWire.Encode(new InputEvent.Move(1, 1));
        var a = s.Seal(MessageType.InputEvent, p)!;
        var b = s.Seal(MessageType.InputEvent, p)!;
        var c = s.Seal(MessageType.InputEvent, p)!;
        Assert.NotNull(o.Open(MessageType.InputEvent, b));
        Assert.Null(o.Open(MessageType.InputEvent, b)); // replay
        Assert.Null(o.Open(MessageType.InputEvent, a)); // older than the last
        Assert.NotNull(o.Open(MessageType.InputEvent, c)); // a gap is fine: only higher counts

        var d = s.Seal(MessageType.InputEvent, p)!;
        d[0] ^= 1;
        Assert.Null(o.Open(MessageType.InputEvent, d)); // payload altered
        var e = s.Seal(MessageType.InputEvent, p)!;
        e[^1] ^= 1;
        Assert.Null(o.Open(MessageType.InputEvent, e)); // tag altered
        Assert.Null(o.Open(MessageType.InputControl, s.Seal(MessageType.InputEvent, p)!)); // the message type is bound
        Assert.Null(o.Open(MessageType.InputEvent, new byte[] { 1, 2, 3 })); // too short
    }

    [Fact]
    public void DirectionAndKeyAreBound()
    {
        var key = InputAuth.ChannelKey(Secret, Nonce);
        var s = new InputAuth.Sealer(key, InputAuth.Direction.SenderToReceiver);
        var reflected = new InputAuth.Opener(key, InputAuth.Direction.ReceiverToSender);
        Assert.Null(reflected.Open(MessageType.InputEvent, s.Seal(MessageType.InputEvent, new byte[] { 1 })!)); // not sent back

        var other = new InputAuth.Opener(InputAuth.ChannelKey(Secret, new byte[16]), InputAuth.Direction.SenderToReceiver);
        Assert.Null(other.Open(MessageType.InputEvent, s.Seal(MessageType.InputEvent, new byte[] { 1 })!)); // another channel's key

        var wrongSecret = new InputAuth.Opener(
            InputAuth.ChannelKey(Enumerable.Range(1, 32).Select(i => (byte)i).ToArray(), Nonce), InputAuth.Direction.SenderToReceiver);
        Assert.Null(wrongSecret.Open(MessageType.InputEvent, s.Seal(MessageType.InputEvent, new byte[] { 1 })!));
    }

    [Fact]
    public void ChannelHelloRoundTripAndPlainForm()
    {
        var proof = InputAuth.ChannelProof(Secret, 9, Nonce);
        var full = new ChannelHello(9, Nonce, proof);
        Assert.Equal(full, ChannelHello.Decode(full.Encode()));
        Assert.Equal(52, full.Encode().Length);
        Assert.Equal(new byte[] { 9, 0, 0, 0 }, new ChannelHello(9).Encode());
        Assert.Equal(new ChannelHello(9), ChannelHello.Decode(new byte[] { 9, 0, 0, 0 }));
        Assert.Equal(new ChannelHello(9), ChannelHello.Decode(new byte[] { 9, 0, 0, 0, 1, 2 })); // a partial proof counts as none
        Assert.Equal(new byte[] { 9, 0, 0, 0 }, ChannelWire.Encode(9)); // the plain form is unchanged
    }

    [Fact]
    public void CableSecretWithoutKeyDiffersFromKeyed()
    {
        var token = Enumerable.Repeat((byte)7, 16).ToArray();
        Assert.NotEqual(Handover.Secret(null, token), Handover.Secret(Enumerable.Repeat((byte)1, 32).ToArray(), token));
    }

    [Fact]
    public void ASpentCounterStopsSealing()
    {
        var s = new InputAuth.Sealer(InputAuth.ChannelKey(Secret, Nonce), InputAuth.Direction.SenderToReceiver);
        typeof(InputAuth.Sealer).GetField("_seq", System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Instance)!
            .SetValue(s, uint.MaxValue - 1);
        Assert.NotNull(s.Seal(MessageType.InputEvent, new byte[] { 1 }));
        Assert.Null(s.Seal(MessageType.InputEvent, new byte[] { 1 })); // open a new channel
    }
}
