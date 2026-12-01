using Afterscreen.Sender.Encode;

namespace Afterscreen.Sender.Session;

/// <summary>
/// Dev (AFTERSCREEN_RECORD=path): logs what the stream loop sends - tile frames and video frames, in send order - so
/// <c>replay-check</c> can composite the picture the way the receiver does and look for wrong tiles offline.
/// Record: 'T' len payload | 'V' keyframe nSets (len set)* len avcc.
/// </summary>
internal static class WireRecorder
{
    private static readonly string? Path = Environment.GetEnvironmentVariable("AFTERSCREEN_RECORD");
    private static FileStream? _fs;
    private static readonly object Gate = new();

    public static bool Enabled => !string.IsNullOrEmpty(Path);

    private static FileStream Open() => _fs ??= new FileStream(Path!, FileMode.Create, FileAccess.Write, FileShare.Read, 1 << 20);

    private static void Int(BinaryWriter w, int v) => w.Write(v);

    public static void Tile(byte[] payload)
    {
        if (!Enabled) return;
        lock (Gate)
        {
            var w = new BinaryWriter(Open(), System.Text.Encoding.UTF8, leaveOpen: true);
            w.Write((byte)'T'); Int(w, payload.Length); w.Write(payload); w.Flush();
        }
    }

    public static void Video(EncodedVideoFrame v)
    {
        if (!Enabled) return;
        lock (Gate)
        {
            var w = new BinaryWriter(Open(), System.Text.Encoding.UTF8, leaveOpen: true);
            w.Write((byte)'V'); w.Write(v.Keyframe);
            var sets = v.Keyframe ? v.ParameterSets : null;
            w.Write((byte)(sets?.Length ?? 0));
            if (sets is not null) foreach (var s in sets) { Int(w, s.Length); w.Write(s); }
            Int(w, v.Avcc.Length); w.Write(v.Avcc); w.Flush();
        }
    }

    public static void Close()
    {
        lock (Gate) { _fs?.Dispose(); _fs = null; }
    }
}
