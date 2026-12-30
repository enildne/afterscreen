using System.Text;
using Afterscreen.Protocol;
using Afterscreen.Sender.Clipboard;
using Afterscreen.Sender.Session;
using Xunit;

namespace Afterscreen.Sender.Tests;

public class ClipboardSharingTests
{
    private sealed class FakeClipboard : IClipboard
    {
        public uint Sequence { get; private set; } = 1;
        public ClipboardRead Kind = ClipboardRead.Content;
        public string Text = "";
        public byte[]? Png;
        public bool Refuse;
        public int Writes;
        public bool Busy;

        public void Copy(string text, ClipboardRead kind = ClipboardRead.Content)
        {
            Png = null;
            Text = text;
            Kind = kind;
            Sequence++;
        }

        public void CopyImage(byte[] png)
        {
            Copy("");
            Png = png;
        }

        public Action? AfterRead;

        public ClipboardRead Read(out ClipboardItem? item, out uint sequence)
        {
            sequence = Sequence;
            var kind = Busy ? ClipboardRead.Busy : Kind;
            item = kind != ClipboardRead.Content ? null : Png is null ? ClipboardItem.OfText(Text) : ClipboardItem.OfImage(Png);
            var after = AfterRead;
            AfterRead = null;
            after?.Invoke();
            return kind;
        }

        public ClipboardWrite Write(ClipboardItem item)
        {
            if (Busy) return ClipboardWrite.Busy;
            Writes++;
            if (Refuse) return ClipboardWrite.Refused;
            if (item.Png is { } png) CopyImage(png);
            else Copy(item.Text!);
            return ClipboardWrite.Done;
        }

        public void Wait(int ms) { }
        public void Wake() { }
        public void Dispose() { }
    }

    private readonly FakeClipboard _clip = new();
    private readonly List<string> _sent = new();
    private bool _ready = true;

    private ClipboardSharing Sharing() =>
        new(_clip, () => _ready, payload => _sent.Add(payload[0] == ClipboardWire.TextKind
            ? Encoding.UTF8.GetString(payload, 1, payload.Length - 1)
            : "image:" + Convert.ToHexString(payload, 1, payload.Length - 1)));

    private static byte[] Text(string text) => ClipboardWire.Encode(ClipboardItem.OfText(text))!;

    [Fact]
    public void OnlyWhatIsCopiedWhileSharingGoesOut()
    {
        var s = Sharing();
        _clip.Copy("before");
        s.Step();
        s.Enabled = true;
        s.Step();
        Assert.Empty(_sent);
        _clip.Copy("after\r\nline");
        s.Step();
        s.Step();
        Assert.Equal(new[] { "after\nline" }, _sent);
        s.Enabled = false;
        _clip.Copy("while off");
        s.Enabled = true;
        s.Step();
        Assert.Single(_sent);
    }

    [Fact]
    public void NothingGoesWhenTheOtherSideStopsDuringTheRead()
    {
        var s = Sharing();
        s.Enabled = true;
        s.Step();
        _clip.Copy("secret");
        _clip.AfterRead = () => _ready = false;
        s.Step();
        Assert.Empty(_sent);
    }

    [Fact]
    public void WhatIsCopiedBeforeTheChannelIsUpStaysHere()
    {
        _ready = false;
        var s = Sharing();
        s.Enabled = true;
        _clip.Copy("early");
        s.Step();
        _ready = true;
        s.Step();
        Assert.Empty(_sent);
        _clip.Copy("late");
        s.Step();
        Assert.Equal(new[] { "late" }, _sent);
    }

    [Fact]
    public void ReceivedTextIsWrittenAndNotSentBack()
    {
        var s = Sharing();
        s.Enabled = true;
        s.Step();
        s.Receive(Text("one\ntwo"));
        s.Step();
        s.Step();
        Assert.Equal("one\r\ntwo", _clip.Text);
        Assert.Empty(_sent);
    }

    [Fact]
    public void NothingIsWrittenWhileOff()
    {
        var s = Sharing();
        s.Receive(Text("x"));
        s.Step();
        Assert.Equal("", _clip.Text);
    }

    [Fact]
    public void ABusyClipboardIsTriedAgain()
    {
        var s = Sharing();
        s.Enabled = true;
        s.Step();
        _clip.Busy = true;
        s.Receive(Text("x"));
        s.Step();
        _clip.Busy = false;
        s.Step();
        Assert.Equal("x", _clip.Text);
        _clip.Copy("mine");
        _clip.Busy = true;
        s.Step();
        _clip.Busy = false;
        s.Step();
        Assert.Equal(new[] { "mine" }, _sent);
    }

    [Fact]
    public void ImagesGoBothWaysAndAreNotSentBack()
    {
        var s = Sharing();
        s.Enabled = true;
        s.Step();
        _clip.CopyImage(new byte[] { 1, 2 });
        s.Step();
        Assert.Equal(new[] { "image:0102" }, _sent);
        s.Receive(ClipboardWire.Encode(ClipboardItem.OfImage(new byte[] { 3 }))!);
        s.Step();
        s.Step();
        Assert.Equal(new byte[] { 3 }, _clip.Png);
        Assert.Single(_sent);
    }

    [Fact]
    public void WhatCannotBeWrittenIsDroppedAndTheNextCopyStillGoes()
    {
        var s = Sharing();
        s.Enabled = true;
        s.Step();
        _clip.Refuse = true;
        s.Receive(ClipboardWire.Encode(ClipboardItem.OfImage(new byte[] { 3 }))!);
        s.Step();
        s.Step();
        Assert.Equal(1, _clip.Writes);
        _clip.Copy("mine");
        s.Step();
        Assert.Equal(new[] { "mine" }, _sent);
    }

    [Fact]
    public void FilesAndExcludedItemsAreNotSent()
    {
        var s = Sharing();
        s.Enabled = true;
        s.Step();
        _clip.Copy("secret", ClipboardRead.Nothing);
        s.Step();
        Assert.Empty(_sent);
    }

    [Fact]
    public void ARaisedNumberWithoutNewContentSendsNothing()
    {
        _clip.Copy("old");
        var s = Sharing();
        s.Enabled = true;
        s.Step();
        _clip.Copy("old"); // as a late rendering does
        s.Step();
        Assert.Empty(_sent);
        _clip.Copy("new");
        s.Step();
        _clip.Copy("new");
        s.Step();
        Assert.Equal(new[] { "new" }, _sent);
    }

    [Fact]
    public void WhatIsCopiedHereBeatsARetryAndTheNewestReceivedBeatsAnOlderOne()
    {
        var s = Sharing();
        s.Enabled = true;
        s.Step();
        _clip.Busy = true;
        s.Receive(Text("theirs"));
        s.Step();
        _clip.Busy = false;
        _clip.Copy("mine");
        s.Step();
        Assert.Equal("mine", _clip.Text);
        Assert.Equal(new[] { "mine" }, _sent);
        _clip.Busy = true;
        s.Receive(Text("first"));
        s.Step();
        s.Receive(Text("second"));
        _clip.Busy = false;
        s.Step();
        Assert.Equal("second", _clip.Text);
    }

    [Fact]
    public void WhatIsCopiedWhileAReadIsStillBeingConvertedIsSentNext()
    {
        var s = Sharing();
        s.Enabled = true;
        s.Step();
        _clip.Copy("first");
        _clip.AfterRead = () => _clip.Copy("second");
        s.Step();
        s.Step();
        Assert.Equal(new[] { "first", "second" }, _sent);
    }

    [Theory]
    [InlineData(true, LinkKind.wifi, true)]
    [InlineData(false, LinkKind.thunderbolt, true)]
    [InlineData(false, LinkKind.usb, true)]
    [InlineData(false, LinkKind.ethernet, false)]
    [InlineData(false, LinkKind.wifi, false)]
    public void TheClipboardGoesOnlyToAPairedReceiverOrOverACable(bool proven, LinkKind link, bool allowed) =>
        Assert.Equal(allowed, SenderSession.ClipboardAllowed(proven, link));
}
