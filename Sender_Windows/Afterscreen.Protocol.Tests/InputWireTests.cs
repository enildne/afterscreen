using System.Text.Json;
using Afterscreen.Protocol;

namespace Afterscreen.Protocol.Tests;

/// <summary>Byte vectors from the Mac's InputWireTests.swift: a sender on any platform must produce these exact bytes.</summary>
public class InputWireTests
{
    [Fact]
    public void EventsRoundTrip()
    {
        InputEvent[] events =
        {
            new InputEvent.Move(-3.5f, 12),
            new InputEvent.Button(0, true, 2),
            new InputEvent.Button(4, false, 1),
            new InputEvent.Scroll(-4, 120, true),
            new InputEvent.Scroll(0, -1, false),
            new InputEvent.Key(0x1D, true, InputModifiers.Alt, false),
            new InputEvent.Key(0x52, false, 0, true),
            new InputEvent.ModifiersChanged((byte)(InputModifiers.Shift | InputModifiers.Meta)),
        };
        foreach (var e in events) Assert.Equal(e, InputWire.DecodeEvent(InputWire.Encode(e)));
    }

    [Fact]
    public void ControlsRoundTrip()
    {
        InputControl[] controls =
        {
            new InputControl.Enter(0.25f, InputControl.Reason.Edge, 0),
            new InputControl.Enter(null, InputControl.Reason.Hotkey, InputModifiers.Alt),
            new InputControl.Leave(1, InputControl.Reason.Click),
            new InputControl.Leave(null, InputControl.Reason.Timeout),
            new InputControl.Release(),
            new InputControl.Keepalive(),
            new InputControl.Mode(2, InputSide.Right),
            new InputControl.Mode(1, InputSide.Bottom),
            new InputControl.Position(0.25f, 0.75f),
            new InputControl.Cycle(),
            new InputControl.Hub(0),
            new InputControl.Hub(1),
        };
        foreach (var c in controls) Assert.Equal(c, InputWire.DecodeControl(InputWire.Encode(c)));
    }

    [Fact]
    public void FixedByteVectors()
    {
        Assert.Equal(new byte[] { 1, 0, 0, 0x80, 0x3F, 0, 0, 0, 0xC0 }, InputWire.Encode(new InputEvent.Move(1, -2)));
        Assert.Equal(new byte[] { 2, 1, 1, 2 }, InputWire.Encode(new InputEvent.Button(1, true, 2)));
        Assert.Equal(new byte[] { 3, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 1 }, InputWire.Encode(new InputEvent.Scroll(0, -1, true)));
        Assert.Equal(new byte[] { 4, 0x1D, 0, 1, 4, 0 }, InputWire.Encode(new InputEvent.Key(0x1D, true, 4, false)));
        Assert.Equal(new byte[] { 5, 9 }, InputWire.Encode(new InputEvent.ModifiersChanged(9)));
        Assert.Equal(new byte[] { 1, 0, 0, 0, 0x3F, 1, 4 }, InputWire.Encode(new InputControl.Enter(0.5f, InputControl.Reason.Hotkey, 4)));
        Assert.Equal(new byte[] { 1, 0, 0, 0xC0, 0x7F, 0, 0 }, InputWire.Encode(new InputControl.Enter(null, InputControl.Reason.Edge, 0)));
        Assert.Equal(new byte[] { 2, 0, 0, 0x80, 0x3F, 2 }, InputWire.Encode(new InputControl.Leave(1, InputControl.Reason.Click)));
        Assert.Equal(new byte[] { 3 }, InputWire.Encode(new InputControl.Release()));
        Assert.Equal(new byte[] { 4 }, InputWire.Encode(new InputControl.Keepalive()));
        Assert.Equal(new byte[] { 5, 2, 0 }, InputWire.Encode(new InputControl.Mode(2, InputSide.Right)));
        Assert.Equal(new byte[] { 5, 1, 3 }, InputWire.Encode(new InputControl.Mode(1, InputSide.Bottom)));
        Assert.Equal(new byte[] { 5, 3, 0 }, InputWire.Encode(new InputControl.Mode(3, InputSide.Right)));
        Assert.Equal(new byte[] { 6, 0, 0, 0, 0x3F, 0, 0, 0x80, 0x3F }, InputWire.Encode(new InputControl.Position(0.5f, 1)));
        Assert.Equal(new byte[] { 5, 2, 1, 3 }, InputWire.Encode(new InputControl.Mode(2, InputSide.Left, 3)));
    }

    [Fact]
    public void NonFiniteMoveIsRejected()
    {
        foreach (var bad in new InputEvent[]
                 {
                     new InputEvent.Move(float.NaN, 0), new InputEvent.Move(0, float.PositiveInfinity),
                     new InputEvent.Move(float.NegativeInfinity, 1),
                 })
            Assert.Throws<FramingException>(() => InputWire.DecodeEvent(InputWire.Encode(bad)));
    }

    [Fact]
    public void ModeFlagsAreOptional()
    {
        Assert.Equal(new InputControl.Mode(2, InputSide.Left, 3), InputWire.DecodeControl(new byte[] { 5, 2, 1, 3 }));
        Assert.Equal(new InputControl.Mode(2, InputSide.Left, 0), InputWire.DecodeControl(new byte[] { 5, 2, 1 })); // an older sender
        Assert.Equal(new InputControl.Mode(2, InputSide.Right, 2), InputWire.DecodeControl(new byte[] { 5, 2, 9, 2 })); // unknown side keeps the flags
    }

    [Fact]
    public void ModeWithoutASideMeansRight()
    {
        Assert.Equal(new InputControl.Mode(1, InputSide.Right), InputWire.DecodeControl(new byte[] { 5, 1 }));
        Assert.Equal(new InputControl.Mode(1, InputSide.Right), InputWire.DecodeControl(new byte[] { 5, 1, 9 })); // an unknown side
        Assert.Equal(new InputControl.Mode(1, InputSide.Top), InputWire.DecodeControl(new byte[] { 5, 1, 2 }));
    }

    [Fact]
    public void PositionIsClamped()
    {
        var data = InputWire.Encode(new InputControl.Leave(7, InputControl.Reason.Edge));
        Assert.Equal(new InputControl.Leave(1, InputControl.Reason.Edge), InputWire.DecodeControl(data));
    }

    [Fact]
    public void CycleAndHubBytes()
    {
        Assert.Equal(new byte[] { 7 }, InputWire.Encode(new InputControl.Cycle()));
        Assert.Equal(new byte[] { 8, 1 }, InputWire.Encode(new InputControl.Hub(1)));
        Assert.Equal(new InputControl.Hub(0), InputWire.DecodeControl(new byte[] { 8, 0 }));
        Assert.Equal(new InputControl.Hub(7), InputWire.DecodeControl(new byte[] { 8, 7 })); // any non-zero means away
        Assert.Equal(new InputControl.Cycle(), InputWire.DecodeControl(new byte[] { 7 }));
    }

    [Fact]
    public void HandoverNonceCarriesTheSenderIdOnlyWhenThereIsOne()
    {
        var with = System.Text.Encoding.UTF8.GetString(JsonWire.Message(MessageType.Handover,
            new HandoverNonce { Nonce = new byte[] { 1, 2 }, SenderID = "abc" }).Payload);
        Assert.Contains("\"senderID\":\"abc\"", with);
        var without = System.Text.Encoding.UTF8.GetString(JsonWire.Message(MessageType.Handover,
            new HandoverNonce { Nonce = new byte[] { 1, 2 } }).Payload);
        Assert.DoesNotContain("senderID", without);
        Assert.Equal("abc", JsonWire.Decode<HandoverNonce>(System.Text.Encoding.UTF8.GetBytes(with)).SenderID);
    }

    [Fact]
    public void BadDataThrows()
    {
        Assert.Throws<FramingException>(() => InputWire.DecodeEvent(Array.Empty<byte>()));
        Assert.Throws<FramingException>(() => InputWire.DecodeEvent(new byte[] { 9 }));
        Assert.Throws<FramingException>(() => InputWire.DecodeEvent(new byte[] { 1, 0, 0 }));
        Assert.Throws<FramingException>(() => InputWire.DecodeControl(new byte[] { 9 }));
        Assert.Throws<FramingException>(() => InputWire.DecodeControl(new byte[] { 0 }));
        Assert.Throws<FramingException>(() => InputWire.DecodeControl(new byte[] { 8 })); // a hub with no value
        var enter = InputWire.Encode(new InputControl.Enter(0, InputControl.Reason.Edge, 0));
        Assert.Throws<FramingException>(() => InputWire.DecodeControl(enter.AsSpan(0, enter.Length - 3)));
        var badReason = InputWire.Encode(new InputControl.Leave(0, InputControl.Reason.Edge));
        badReason[^1] = 99;
        Assert.Throws<FramingException>(() => InputWire.DecodeControl(badReason));
    }

    [Fact]
    public void TypesAreNewAndUnique()
    {
        Assert.Equal(0x2A, (byte)MessageType.InputEvent);
        Assert.Equal(0x2B, (byte)MessageType.InputControl);
        Assert.Equal(0x2C, (byte)MessageType.StreamStop);
        Assert.Equal(0x2D, (byte)MessageType.StreamRequest);
        var all = Enum.GetValues<MessageType>().Select(t => (byte)t).ToArray();
        Assert.Equal(all.Length, all.Distinct().Count());
    }

    [Fact]
    public void ReceiverOptionsSayWhetherTheStreamIsFullScreen()
    {
        static ReceiverOptions Options(ReceiverPresentation p, bool? full) => new() { Presentation = p, FullScreen = full };
        Assert.True(Options(ReceiverPresentation.window, true).IsFullScreen); // a window turned full screen
        Assert.False(Options(ReceiverPresentation.window, false).IsFullScreen);
        Assert.False(Options(ReceiverPresentation.window, null).IsFullScreen); // an older receiver: the presentation tells
        Assert.True(Options(ReceiverPresentation.space, null).IsFullScreen);
        Assert.True(Options(ReceiverPresentation.cover, null).IsFullScreen);
        // A receiver that does not say decodes
        var json = JsonWire.Encode(Options(ReceiverPresentation.window, true));
        Assert.True(JsonWire.Decode<ReceiverOptions>(json).FullScreen);
        var node = System.Text.Json.Nodes.JsonNode.Parse(json)!.AsObject();
        node.Remove("fullScreen");
        Assert.Null(JsonWire.Decode<ReceiverOptions>(System.Text.Encoding.UTF8.GetBytes(node.ToJsonString())).FullScreen);
    }

    private const string OldWelcome =
        "{\"protocolVersion\":11,\"name\":\"a\",\"modelID\":\"b\",\"marketingName\":\"c\",\"osVersion\":\"d\",\"gpuNames\":[]," +
        "\"panelPixels\":{\"width\":1,\"height\":1},\"panelPoints\":{\"width\":1,\"height\":1},\"hevcDecode\":true,\"h264Decode\":true," +
        "\"bc7\":true,\"hevcMain10Decode\":false,\"audioPlayback\":false,\"channelToken\":0}";

    [Fact]
    public void WelcomeInputInjectionAndStreamPauseAreOptional()
    {
        var old = JsonWire.Decode<Welcome>(System.Text.Encoding.UTF8.GetBytes(OldWelcome));
        Assert.Null(old.InputInjection);
        Assert.Null(old.StreamPause); // an older receiver keeps the stream
        old.InputInjection = true;
        old.StreamPause = true;
        var again = JsonWire.Decode<Welcome>(JsonWire.Encode(old));
        Assert.True(again.InputInjection);
        Assert.True(again.StreamPause);
    }
}
