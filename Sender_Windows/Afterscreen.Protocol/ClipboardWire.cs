using System.Text;

namespace Afterscreen.Protocol;

/// <summary>What is on a clipboard that is shared: text (LF or the system's line ends) or a PNG image, one of the two.</summary>
public sealed record ClipboardItem(string? Text, byte[]? Png)
{
    public static ClipboardItem OfText(string text) => new(text, null);
    public static ClipboardItem OfImage(byte[] png) => new(null, png);
}

/// <summary>
/// Shared clipboard, message <see cref="MessageType.Clipboard"/> on the cursor channel, both ways. The payload is u8 kind, then the data:
/// kind 1 is UTF-8 text with LF line ends (1 byte to 1 MiB), kind 2 is the bytes of a PNG file (1 byte to 16 MiB). One message each, never
/// split. Kind 0 is not content: one byte, 1 or 0, says
/// whether the side sending it shares now. Every kind is sealed like the input messages (<see cref="InputAuth"/>, the same counters) and not encrypted.
/// </summary>
public static class ClipboardWire
{
    public const byte StateKind = 0;
    public const byte TextKind = 1;
    public const byte ImageKind = 2;
    public const int MaxTextBytes = 1 << 20;
    public const int MaxImageBytes = 16 << 20;

    private static readonly UTF8Encoding Strict = new(encoderShouldEmitUTF8Identifier: false, throwOnInvalidBytes: true);

    /// <summary>The payload saying this side's sharing is on or off now.</summary>
    public static byte[] EncodeState(bool on) => new[] { StateKind, on ? (byte)1 : (byte)0 };

    /// <summary>Whether the other side shares now, or null when the payload does not say that.</summary>
    public static bool? DecodeState(ReadOnlySpan<byte> payload) =>
        payload.Length == 2 && payload[0] == StateKind && payload[1] <= 1 ? payload[1] == 1 : null;

    /// <summary>The payload for this item, or null when it is empty or over the limit.</summary>
    public static byte[]? Encode(ClipboardItem item)
    {
        if (item.Png is { } png) return png.Length is > 0 and <= MaxImageBytes ? Payload(ImageKind, png) : null;
        // Every UTF-16 unit is at least one byte and CRLF halves at most: longer than this cannot fit
        if (item.Text is not { } text || text.Length > MaxTextBytes * 2) return null;
        // A lone surrogate becomes U+FFFD rather than an error
        var bytes = Encoding.UTF8.GetBytes(text.Replace("\r\n", "\n"));
        return bytes.Length is > 0 and <= MaxTextBytes ? Payload(TextKind, bytes) : null;
    }

    /// <summary>The item (text with LF line ends), or null: unknown kind, empty, over the limit or not UTF-8.</summary>
    public static ClipboardItem? Decode(ReadOnlySpan<byte> payload)
    {
        if (payload.Length < 2) return null;
        var data = payload[1..];
        switch (payload[0])
        {
            case TextKind:
                if (data.Length > MaxTextBytes) return null;
                try { return ClipboardItem.OfText(Strict.GetString(data)); }
                catch (DecoderFallbackException) { return null; }
            case ImageKind:
                return data.Length > MaxImageBytes ? null : ClipboardItem.OfImage(data.ToArray());
            default:
                return null;
        }
    }

    /// <summary>The line ends Windows programs expect.</summary>
    public static string ToWindowsLineEnds(string text) => text.Replace("\r\n", "\n").Replace("\n", "\r\n");

    private static byte[] Payload(byte kind, byte[] data)
    {
        var payload = new byte[data.Length + 1];
        payload[0] = kind;
        data.CopyTo(payload, 1);
        return payload;
    }
}
