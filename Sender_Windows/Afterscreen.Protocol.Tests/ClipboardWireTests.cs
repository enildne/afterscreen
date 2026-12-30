using System.Text;
using Afterscreen.Protocol;
using Xunit;

namespace Afterscreen.Protocol.Tests;

public class ClipboardWireTests
{
    private static byte[]? Text(string text) => ClipboardWire.Encode(ClipboardItem.OfText(text));
    private static byte[]? Image(byte[] png) => ClipboardWire.Encode(ClipboardItem.OfImage(png));

    [Fact]
    public void TextIsKindOneThenUtf8WithLfLineEnds()
    {
        var payload = Text("가\r\n나\n")!;
        Assert.Equal(new byte[] { 1 }.Concat(Encoding.UTF8.GetBytes("가\n나\n")).ToArray(), payload);
        Assert.Equal("가\n나\n", ClipboardWire.Decode(payload)!.Text);
        Assert.Equal("a\r\nb\r\n", ClipboardWire.ToWindowsLineEnds("a\nb\r\n"));
    }

    [Fact]
    public void AnImageIsKindTwoThenTheFileBytes()
    {
        var payload = Image(new byte[] { 9, 8 })!;
        Assert.Equal(new byte[] { 2, 9, 8 }, payload);
        var item = ClipboardWire.Decode(payload)!;
        Assert.Null(item.Text);
        Assert.Equal(new byte[] { 9, 8 }, item.Png);
    }

    [Fact]
    public void LimitsUnknownKindsAndBrokenTextAreRefused()
    {
        Assert.Null(Text(""));
        Assert.NotNull(Text(new string('a', ClipboardWire.MaxTextBytes)));
        Assert.Null(Text(new string('a', ClipboardWire.MaxTextBytes + 1)));
        Assert.Null(Text(new string('가', ClipboardWire.MaxTextBytes / 2)));
        Assert.NotNull(Image(new byte[ClipboardWire.MaxImageBytes]));
        Assert.Null(Image(new byte[ClipboardWire.MaxImageBytes + 1]));
        Assert.Null(Image(Array.Empty<byte>()));
        Assert.Null(ClipboardWire.Decode(Array.Empty<byte>()));
        Assert.Null(ClipboardWire.Decode(new byte[] { 1 }));
        Assert.Null(ClipboardWire.Decode(new byte[] { 3, 1 }));
        Assert.Null(ClipboardWire.Decode(new byte[] { 1, 0xC3 }));
        var tooLong = new byte[ClipboardWire.MaxTextBytes + 2];
        tooLong[0] = 1;
        Assert.Null(ClipboardWire.Decode(tooLong));
        var tooBig = new byte[ClipboardWire.MaxImageBytes + 2];
        tooBig[0] = 2;
        Assert.Null(ClipboardWire.Decode(tooBig));
    }

    [Fact]
    public void TheSealCoversTheClipboardType()
    {
        var key = new byte[32];
        var sealedPayload = new InputAuth.Sealer(key, InputAuth.Direction.SenderToReceiver).Seal(MessageType.Clipboard, new byte[] { 1 })!;
        Assert.Null(new InputAuth.Opener(key, InputAuth.Direction.SenderToReceiver).Open(MessageType.InputEvent, sealedPayload));
        Assert.Equal(new byte[] { 1 }, new InputAuth.Opener(key, InputAuth.Direction.SenderToReceiver).Open(MessageType.Clipboard, sealedPayload));
    }

    [Fact]
    public void StateSaysOnOrOffAndIsNotContent()
    {
        Assert.Equal(new byte[] { 0, 1 }, ClipboardWire.EncodeState(true));
        Assert.Equal(new byte[] { 0, 0 }, ClipboardWire.EncodeState(false));
        Assert.True(ClipboardWire.DecodeState(new byte[] { 0, 1 }));
        Assert.False(ClipboardWire.DecodeState(new byte[] { 0, 0 }));
        Assert.Null(ClipboardWire.Decode(ClipboardWire.EncodeState(true)));
    }

    [Theory]
    [InlineData(new byte[] { })]
    [InlineData(new byte[] { 0 })]
    [InlineData(new byte[] { 0, 2 })]
    [InlineData(new byte[] { 0, 1, 1 })]
    [InlineData(new byte[] { 1, 1 })]
    public void OtherPayloadsAreNotAState(byte[] payload) => Assert.Null(ClipboardWire.DecodeState(payload));
}
