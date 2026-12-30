using System.Buffers.Binary;
using System.Drawing;
using System.Drawing.Imaging;
using Afterscreen.Sender.Clipboard;
using Xunit;

namespace Afterscreen.Sender.Tests;

public class ClipboardImageTests
{
    // 2x2: red, green on top; blue, transparent below
    private static byte[] Png()
    {
        using var bitmap = new Bitmap(2, 2, PixelFormat.Format32bppArgb);
        bitmap.SetPixel(0, 0, Color.FromArgb(255, 255, 0, 0));
        bitmap.SetPixel(1, 0, Color.FromArgb(255, 0, 255, 0));
        bitmap.SetPixel(0, 1, Color.FromArgb(255, 0, 0, 255));
        bitmap.SetPixel(1, 1, Color.FromArgb(0, 0, 0, 0));
        using var stream = new MemoryStream();
        bitmap.Save(stream, ImageFormat.Png);
        return stream.ToArray();
    }

    private static Color[] Pixels(byte[] png)
    {
        using var stream = new MemoryStream(png);
        using var b = new Bitmap(stream);
        return new[] { b.GetPixel(0, 0), b.GetPixel(1, 0), b.GetPixel(0, 1), b.GetPixel(1, 1) };
    }

    [Fact]
    public void TheBitmapForOtherProgramsKeepsTheRowsAndTurnsTransparencyWhite()
    {
        var dib = ClipboardImage.ToDib(Png())!;
        Assert.Equal(40 + 16, dib.Length);
        var back = Pixels(ClipboardImage.FromDib(dib)!);
        Assert.Equal(new[] { Color.Red.ToArgb(), Color.Lime.ToArgb(), Color.Blue.ToArgb(), Color.White.ToArgb() },
            back.Select(c => c.ToArgb()).ToArray());
    }

    [Fact]
    public void AnAlphaChannelInAV5BitmapSurvives()
    {
        var dib = new byte[124 + 8];
        BinaryPrimitives.WriteInt32LittleEndian(dib, 124);
        BinaryPrimitives.WriteInt32LittleEndian(dib.AsSpan(4), 2);
        BinaryPrimitives.WriteInt32LittleEndian(dib.AsSpan(8), -1);
        BinaryPrimitives.WriteUInt16LittleEndian(dib.AsSpan(12), 1);
        BinaryPrimitives.WriteUInt16LittleEndian(dib.AsSpan(14), 32);
        BinaryPrimitives.WriteInt32LittleEndian(dib.AsSpan(16), 3);
        BinaryPrimitives.WriteUInt32LittleEndian(dib.AsSpan(40), 0x00FF0000);
        BinaryPrimitives.WriteUInt32LittleEndian(dib.AsSpan(44), 0x0000FF00);
        BinaryPrimitives.WriteUInt32LittleEndian(dib.AsSpan(48), 0x000000FF);
        BinaryPrimitives.WriteUInt32LittleEndian(dib.AsSpan(52), 0xFF000000);
        new byte[] { 0, 0, 255, 255, 0, 0, 0, 0 }.CopyTo(dib, 124);
        using var stream = new MemoryStream(ClipboardImage.FromDib(dib)!);
        using var b = new Bitmap(stream);
        Assert.Equal(255, b.GetPixel(0, 0).R);
        Assert.Equal(255, b.GetPixel(0, 0).A);
        Assert.Equal(0, b.GetPixel(1, 0).A);
    }

    [Fact]
    public void PaddingAfterThePngIsCutAndBrokenOrHugeOnesAreRefused()
    {
        var png = Png();
        Assert.Equal(png, ClipboardImage.Trim(png.Concat(new byte[7]).ToArray()));
        Assert.Null(ClipboardImage.Trim(png[..^4]));
        Assert.Null(ClipboardImage.ToDib(new byte[] { 1, 2, 3 }));
        var huge = (byte[])png.Clone();
        BinaryPrimitives.WriteUInt32BigEndian(huge.AsSpan(16), 60000);
        BinaryPrimitives.WriteUInt32BigEndian(huge.AsSpan(20), 60000);
        Assert.Null(ClipboardImage.Trim(huge));
        Assert.Null(ClipboardImage.FromDib(new byte[12]));
    }
}
