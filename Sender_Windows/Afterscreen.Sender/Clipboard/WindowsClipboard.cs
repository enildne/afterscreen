using System.Runtime.InteropServices;
using Afterscreen.Protocol;

namespace Afterscreen.Sender.Clipboard;

/// <summary>
/// The Win32 clipboard. Writing needs a window that owns the clipboard, so a message-only window is made on the sharing thread, which
/// pumps its messages in <see cref="Wait"/> (another program emptying the clipboard sends one and waits for it).
/// </summary>
public sealed class WindowsClipboard : IClipboard
{
    private readonly AutoResetEvent _wake = new(false);
    private IntPtr _window;
    private bool _disposed;

    public uint Sequence => GetClipboardSequenceNumber();

    public void Wake()
    {
        try { _wake.Set(); } catch (ObjectDisposedException) { /* already gone */ }
    }

    public void Wait(int ms)
    {
        EnsureWindow();
        var handles = new[] { _wake.SafeWaitHandle.DangerousGetHandle() };
        MsgWaitForMultipleObjects(1, handles, false, (uint)ms, QsAllInput);
        while (PeekMessage(out var msg, IntPtr.Zero, 0, 0, PmRemove)) DispatchMessage(ref msg);
    }

    public ClipboardRead Read(out ClipboardItem? item, out uint sequence)
    {
        item = null;
        sequence = 0;
        EnsureWindow();
        if (!OpenClipboard(_window)) return ClipboardRead.Busy;
        string? text = null;
        byte[]? png = null, dib = null;
        try
        {
            // Files, and what a password manager and the like ask monitors to leave alone
            if (IsClipboardFormatAvailable(CfHdrop) || IsClipboardFormatAvailable(ExcludeFormat)) return ClipboardRead.Nothing;
            if (IsClipboardFormatAvailable(HistoryFormat) && ReadDword(HistoryFormat) == 0) return ClipboardRead.Nothing;
            if (IsClipboardFormatAvailable(CloudFormat) && ReadDword(CloudFormat) == 0) return ClipboardRead.Nothing;
            // The formats are listed in the order the program put them: the first of image and text is what it meant most
            uint first = 0;
            for (var f = EnumClipboardFormats(0); f != 0 && first == 0; f = EnumClipboardFormats(f))
                if (f == CfUnicodeText || f == PngFormat || f == CfDib || f == CfDibV5) first = f;
            if (first == 0) return ClipboardRead.Nothing;
            if (first == CfUnicodeText)
            {
                // UTF-16 bytes beyond this cannot fit in the message
                if (Bytes(CfUnicodeText, ClipboardWire.MaxTextBytes * 4L + 2) is not { } raw) return ClipboardRead.Nothing;
                var all = System.Text.Encoding.Unicode.GetString(raw, 0, raw.Length & ~1);
                var end = all.IndexOf('\0');
                text = end < 0 ? all : all[..end];
            }
            else if (IsClipboardFormatAvailable(PngFormat))
            {
                // The memory may be rounded up a little past the message's limit
                png = Bytes(PngFormat, ClipboardWire.MaxImageBytes + 0x10000L);
            }
            else
            {
                dib = Bytes(first == CfDibV5 ? CfDibV5 : CfDib, MaxDibBytes);
            }
        }
        finally
        {
            // Taken while the clipboard is still ours, after any format has been rendered for the reading
            sequence = GetClipboardSequenceNumber();
            CloseClipboard();
        }
        // Converted with the clipboard closed, so that it is not held from other programs meanwhile
        if (png is not null) png = ClipboardImage.Trim(png);
        else if (dib is not null) png = ClipboardImage.FromDib(dib);
        if (!string.IsNullOrEmpty(text)) item = ClipboardItem.OfText(text);
        else if (png is { Length: <= ClipboardWire.MaxImageBytes }) item = ClipboardItem.OfImage(png);
        return item is null ? ClipboardRead.Nothing : ClipboardRead.Content;
    }

    public ClipboardWrite Write(ClipboardItem item)
    {
        var formats = new List<(uint Format, byte[] Data)>();
        if (item.Text is { } text) formats.Add((CfUnicodeText, System.Text.Encoding.Unicode.GetBytes(text + "\0")));
        else
        {
            // PNG for programs that read it (it keeps transparency), a bitmap for the rest
            if (item.Png is not { } png || ClipboardImage.ToDib(png) is not { } dib) return ClipboardWrite.Refused;
            formats.Add((PngFormat, png));
            formats.Add((CfDib, dib));
        }
        EnsureWindow();
        if (!OpenClipboard(_window)) return ClipboardWrite.Busy;
        try
        {
            if (!EmptyClipboard()) return ClipboardWrite.Busy;
            foreach (var (format, data) in formats)
                if (!Set(format, data)) return ClipboardWrite.Refused;
            return ClipboardWrite.Done;
        }
        finally { CloseClipboard(); }
    }

    private static bool Set(uint format, byte[] data)
    {
        var memory = GlobalAlloc(GmemMoveable, (UIntPtr)data.Length);
        if (memory == IntPtr.Zero) return false;
        var p = GlobalLock(memory);
        if (p == IntPtr.Zero) { GlobalFree(memory); return false; }
        Marshal.Copy(data, 0, p, data.Length);
        GlobalUnlock(memory);
        // The clipboard owns the memory once it takes it
        if (SetClipboardData(format, memory) != IntPtr.Zero) return true;
        GlobalFree(memory);
        return false;
    }

    private static byte[]? Bytes(uint format, long limit)
    {
        var handle = GetClipboardData(format);
        if (handle == IntPtr.Zero) return null;
        var size = (long)GlobalSize(handle);
        if (size <= 0 || size > limit) return null;
        var p = GlobalLock(handle);
        if (p == IntPtr.Zero) return null;
        try
        {
            var data = new byte[size];
            Marshal.Copy(p, data, 0, data.Length);
            return data;
        }
        finally { GlobalUnlock(handle); }
    }

    private static uint ReadDword(uint format)
    {
        var handle = GetClipboardData(format);
        if (handle == IntPtr.Zero || (long)GlobalSize(handle) < 4) return 0;
        var p = GlobalLock(handle);
        if (p == IntPtr.Zero) return 0;
        try { return (uint)Marshal.ReadInt32(p); }
        finally { GlobalUnlock(handle); }
    }

    private void EnsureWindow()
    {
        if (_window == IntPtr.Zero && !_disposed)
            _window = CreateWindowEx(0, "STATIC", null, 0, 0, 0, 0, 0, HwndMessage, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero);
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        if (_window != IntPtr.Zero) DestroyWindow(_window);
        _window = IntPtr.Zero;
        _wake.Dispose();
    }

    private static readonly uint ExcludeFormat = RegisterClipboardFormat("ExcludeClipboardContentFromMonitorProcessing");
    private static readonly uint HistoryFormat = RegisterClipboardFormat("CanIncludeInClipboardHistory");
    private static readonly uint CloudFormat = RegisterClipboardFormat("CanUploadToCloudClipboard");
    private static readonly uint PngFormat = RegisterClipboardFormat("PNG");
    private static readonly IntPtr HwndMessage = new(-3);
    // A bitmap is uncompressed, many times its PNG
    private const long MaxDibBytes = ClipboardImage.MaxPixels * 4 + 0x10000;
    private const uint CfDib = 8, CfUnicodeText = 13, CfHdrop = 15, CfDibV5 = 17;
    private const uint GmemMoveable = 0x0002, QsAllInput = 0x04FF, PmRemove = 1;

    [StructLayout(LayoutKind.Sequential)]
    private struct Msg { public IntPtr Window; public uint Message; public UIntPtr W; public IntPtr L; public uint Time; public int X, Y; }

    [DllImport("user32.dll")] private static extern uint GetClipboardSequenceNumber();
    [DllImport("user32.dll")] private static extern bool OpenClipboard(IntPtr owner);
    [DllImport("user32.dll")] private static extern bool CloseClipboard();
    [DllImport("user32.dll")] private static extern bool EmptyClipboard();
    [DllImport("user32.dll")] private static extern bool IsClipboardFormatAvailable(uint format);
    [DllImport("user32.dll")] private static extern IntPtr GetClipboardData(uint format);
    [DllImport("user32.dll")] private static extern uint EnumClipboardFormats(uint format);
    [DllImport("user32.dll")] private static extern IntPtr SetClipboardData(uint format, IntPtr memory);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern uint RegisterClipboardFormat(string name);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern IntPtr CreateWindowEx(uint exStyle, string className, string? name, uint style, int x, int y, int width, int height,
        IntPtr parent, IntPtr menu, IntPtr instance, IntPtr param);
    [DllImport("user32.dll")] private static extern bool DestroyWindow(IntPtr window);
    [DllImport("user32.dll")] private static extern uint MsgWaitForMultipleObjects(uint count, IntPtr[] handles, bool waitAll, uint ms, uint wakeMask);
    [DllImport("user32.dll")] private static extern bool PeekMessage(out Msg msg, IntPtr window, uint min, uint max, uint remove);
    [DllImport("user32.dll")] private static extern IntPtr DispatchMessage(ref Msg msg);
    [DllImport("kernel32.dll")] private static extern IntPtr GlobalAlloc(uint flags, UIntPtr bytes);
    [DllImport("kernel32.dll")] private static extern IntPtr GlobalFree(IntPtr memory);
    [DllImport("kernel32.dll")] private static extern IntPtr GlobalLock(IntPtr memory);
    [DllImport("kernel32.dll")] private static extern bool GlobalUnlock(IntPtr memory);
    [DllImport("kernel32.dll")] private static extern UIntPtr GlobalSize(IntPtr memory);
}
