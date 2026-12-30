using System.Buffers.Binary;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

namespace Afterscreen.Sender.Clipboard;

/// <summary>PNG to and from the clipboard's device-independent bitmaps (CF_DIB, CF_DIBV5).</summary>
public static class ClipboardImage
{
    /// <summary>An image with more pixels than this is not decoded: a small file can claim an enormous size.</summary>
    public const long MaxPixels = 40L << 20;

    private static readonly byte[] Signature = { 0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A };

    /// <summary>
    /// The PNG without what follows its end chunk (clipboard memory is rounded up), or null when it is not a whole PNG of a
    /// reasonable size.
    /// </summary>
    public static byte[]? Trim(byte[] data)
    {
        if (data.Length < 33 || !data.AsSpan(0, 8).SequenceEqual(Signature)) return null;
        if (!data.AsSpan(12, 4).SequenceEqual("IHDR"u8)) return null;
        long width = BinaryPrimitives.ReadUInt32BigEndian(data.AsSpan(16));
        long height = BinaryPrimitives.ReadUInt32BigEndian(data.AsSpan(20));
        if (width is 0 or > 65535 || height is 0 or > 65535 || width * height > MaxPixels) return null;
        var at = 8L;
        while (at + 12 <= data.Length)
        {
            var length = BinaryPrimitives.ReadUInt32BigEndian(data.AsSpan((int)at));
            var next = at + 12 + length;
            if (next > data.Length) return null;
            if (data.AsSpan((int)at + 4, 4).SequenceEqual("IEND"u8))
                return next == data.Length ? data : data.AsSpan(0, (int)next).ToArray();
            at = next;
        }
        return null;
    }

    /// <summary>A packed DIB (header, masks or palette, pixels) as PNG, or null when it cannot be read.</summary>
    public static byte[]? FromDib(byte[] dib)
    {
        if (dib.Length < 40) return null;
        var header = BinaryPrimitives.ReadInt32LittleEndian(dib);
        var width = BinaryPrimitives.ReadInt32LittleEndian(dib.AsSpan(4));
        var height = BinaryPrimitives.ReadInt32LittleEndian(dib.AsSpan(8));
        var bits = BinaryPrimitives.ReadUInt16LittleEndian(dib.AsSpan(14));
        var compression = BinaryPrimitives.ReadInt32LittleEndian(dib.AsSpan(16));
        var used = BinaryPrimitives.ReadInt32LittleEndian(dib.AsSpan(32));
        if (header < 40 || header > dib.Length || width is <= 0 or > 65535 || height is 0 or < -65535 or > 65535) return null;
        var rows = Math.Abs(height);
        if ((long)width * rows > MaxPixels || used is < 0 or > 256) return null;
        const int rgb = 0, bitfields = 3;
        var colors = used != 0 ? used : bits <= 8 ? 1 << bits : 0;
        long offset = header + (header == 40 && compression == bitfields ? 12 : 0) + colors * 4L;
        var stride = ((long)width * bits + 31) / 32 * 4;
        // Some producers repeat the three masks after a V4 or V5 header
        if (header > 40 && compression == bitfields && dib.Length - offset == stride * rows + 12) offset += 12;
        try
        {
            using var bitmap = bits == 32 && compression is rgb or bitfields
                ? From32(dib, offset, width, height, header, compression)
                : FromFile(dib, offset);
            if (bitmap is null) return null;
            using var png = new MemoryStream();
            bitmap.Save(png, ImageFormat.Png);
            return png.ToArray();
        }
        catch (Exception ex) when (ex is ArgumentException or ExternalException or OutOfMemoryException)
        {
            return null;
        }
    }

    // 32 bits by hand, so that an alpha channel survives (GDI+ drops it from a BMP)
    private static Bitmap? From32(byte[] dib, long offset, int width, int height, int header, int compression)
    {
        var rows = Math.Abs(height);
        var stride = width * 4;
        if (offset + (long)stride * rows > dib.Length) return null;
        // Only the usual BGRA order; other masks go to GDI+
        if (compression == 3 && BinaryPrimitives.ReadUInt32LittleEndian(dib.AsSpan(40)) != 0x00FF0000) return FromFile(dib, offset);
        var alpha = header >= 108 && BinaryPrimitives.ReadUInt32LittleEndian(dib.AsSpan(52)) == 0xFF000000;
        if (alpha)
        {
            // All zero: the channel is not used
            alpha = false;
            for (var i = offset + 3; i < offset + (long)stride * rows; i += 4)
                if (dib[i] != 0) { alpha = true; break; }
        }
        var bitmap = new Bitmap(width, rows, alpha ? PixelFormat.Format32bppArgb : PixelFormat.Format32bppRgb);
        var data = bitmap.LockBits(new Rectangle(0, 0, width, rows), ImageLockMode.WriteOnly, bitmap.PixelFormat);
        try
        {
            for (var y = 0; y < rows; y++)
            {
                // A positive height is stored bottom row first
                var from = height > 0 ? rows - 1 - y : y;
                Marshal.Copy(dib, (int)(offset + (long)from * stride), data.Scan0 + y * data.Stride, stride);
            }
        }
        finally { bitmap.UnlockBits(data); }
        return bitmap;
    }

    private static Bitmap FromFile(byte[] dib, long offset)
    {
        var file = new byte[14 + dib.Length];
        file[0] = (byte)'B';
        file[1] = (byte)'M';
        BinaryPrimitives.WriteInt32LittleEndian(file.AsSpan(2), file.Length);
        BinaryPrimitives.WriteInt32LittleEndian(file.AsSpan(10), (int)(14 + offset));
        dib.CopyTo(file, 14);
        using var stream = new MemoryStream(file);
        using var loaded = new Bitmap(stream);
        // A copy that does not depend on the stream
        return new Bitmap(loaded);
    }

    /// <summary>A 32-bit CF_DIB of this PNG for programs that do not read PNG; transparency shows as white. Null when unreadable.</summary>
    public static byte[]? ToDib(byte[] png)
    {
        if (Trim(png) is null) return null;
        try
        {
            using var stream = new MemoryStream(png);
            using var source = new Bitmap(stream);
            var width = source.Width;
            var height = source.Height;
            using var flat = new Bitmap(width, height, PixelFormat.Format32bppRgb);
            using (var g = Graphics.FromImage(flat))
            {
                g.Clear(Color.White);
                g.DrawImage(source, new Rectangle(0, 0, width, height), 0, 0, width, height, GraphicsUnit.Pixel);
            }
            var stride = width * 4;
            var dib = new byte[40 + stride * height];
            BinaryPrimitives.WriteInt32LittleEndian(dib, 40);
            BinaryPrimitives.WriteInt32LittleEndian(dib.AsSpan(4), width);
            BinaryPrimitives.WriteInt32LittleEndian(dib.AsSpan(8), height);
            BinaryPrimitives.WriteUInt16LittleEndian(dib.AsSpan(12), 1);
            BinaryPrimitives.WriteUInt16LittleEndian(dib.AsSpan(14), 32);
            BinaryPrimitives.WriteInt32LittleEndian(dib.AsSpan(20), stride * height);
            var data = flat.LockBits(new Rectangle(0, 0, width, height), ImageLockMode.ReadOnly, PixelFormat.Format32bppRgb);
            try
            {
                for (var y = 0; y < height; y++)
                    Marshal.Copy(data.Scan0 + y * data.Stride, dib, 40 + (height - 1 - y) * stride, stride);
            }
            finally { flat.UnlockBits(data); }
            return dib;
        }
        catch (Exception ex) when (ex is ArgumentException or ExternalException or OutOfMemoryException)
        {
            return null;
        }
    }
}
