using Afterscreen.Protocol;
using Vortice.MediaFoundation;

namespace Afterscreen.Sender.Encode;

/// <summary>
/// Diagnostic (<c>replay-check log</c>): replays a <c>WireRecorder</c> log the way the receiver composites it (tile
/// image + video picture, masked tiles show the latest decoded video picture, BC7/BC1 runs clear the mask) and prints,
/// over time, how many sampled pixels are light grey. A steady scroll of grey chips that drops grey is the symptom.
/// </summary>
internal static class ReplayCheck
{
    private sealed record Ev(char Kind, byte[] Payload, EncodedVideoFrame? Video);

    private static readonly int[] Weights = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

    public static int Run(string path)
    {
        var events = new List<Ev>();
        using (var br = new BinaryReader(File.OpenRead(path)))
        {
            while (br.BaseStream.Position < br.BaseStream.Length)
            {
                var kind = (char)br.ReadByte();
                if (kind == 'T') events.Add(new Ev('T', br.ReadBytes(br.ReadInt32()), null));
                else if (kind == 'V')
                {
                    var key = br.ReadBoolean();
                    var n = br.ReadByte();
                    byte[][]? sets = n > 0 ? new byte[n][] : null;
                    for (var i = 0; i < n; i++) sets![i] = br.ReadBytes(br.ReadInt32());
                    var avcc = br.ReadBytes(br.ReadInt32());
                    events.Add(new Ev('V', Array.Empty<byte>(), new EncodedVideoFrame { Keyframe = key, Avcc = avcc, ParameterSets = sets }));
                }
                else break;
            }
        }
        if (int.TryParse(Environment.GetEnvironmentVariable("REPLAY_MAX_T"), out var maxT) && maxT > 0)
        {
            var seen = 0; var cut = events.Count;
            for (var i = 0; i < events.Count; i++) if (events[i].Kind == 'T' && ++seen == maxT) { cut = i + 1; break; }
            events = events.Take(cut).ToList();
        }
        var videos = events.Where(e => e.Kind == 'V').Select(e => e.Video!).ToList();
        Console.WriteLine($"log: {events.Count(e => e.Kind == 'T')} tile frames, {videos.Count} video frames");
        var tenBit = Environment.GetEnvironmentVariable("AFTERSCREEN_TENBIT") != "0";
        MediaFactory.MFStartup(true).CheckError();
        var pics = videos.Count > 0 ? DecodeCheck.Decode(videos, tenBit) : new List<DecodeCheck.Pic>();
        Console.WriteLine($"decoded {pics.Count} pictures ({(tenBit ? "10" : "8")}-bit); " +
                          (pics.Count != videos.Count ? "WARNING: decoded != sent" : "1:1"));

        TileGeometry? g = null;
        var img = Array.Empty<byte>();
        var mask = Array.Empty<bool>();
        int vi = -1, w = 0, h = 0, measured = 0, tileIdx = 0;
        var series = new List<(int idx, int tf, int shown, int gray, int white, int other, int vgray)>();
        var dump = int.TryParse(Environment.GetEnvironmentVariable("REPLAY_DUMP"), out var dumpAt) ? dumpAt : -1;
        foreach (var e in events)
        {
            if (e.Kind == 'V') { vi++; continue; }
            tileIdx++;
            Apply(e.Payload, ref g, ref img, ref mask, ref w, ref h);
            if (g is null || tileIdx % 4 != 0) continue;       // sample every 4th tile frame
            var geo = g.Value;
            var pic = vi >= 0 && vi < pics.Count ? pics[vi] : null;
            int gray = 0, white = 0, other = 0, vgray = 0;
            for (var y = 4; y < h; y += 6)
                for (var x = 4; x < w; x += 6)
                {
                    var t = (y / geo.TilePixels) * geo.TilesX + x / geo.TilePixels;
                    int r, gg, b;
                    if (mask[t] && pic is not null) (r, gg, b) = pic.Rgb(x, Math.Min(y, pic.H - 1));
                    else { var o = (y * w + x) * 3; r = img[o]; gg = img[o + 1]; b = img[o + 2]; }
                    if (pic is not null)
                    {
                        var (vr, vg, vb) = pic.Rgb(x, Math.Min(y, pic.H - 1));
                        if (Math.Min(vr, Math.Min(vg, vb)) >= 238 && Math.Max(vr, Math.Max(vg, vb)) <= 246) vgray++;
                    }
                    var mx = Math.Max(r, Math.Max(gg, b));
                    var mn = Math.Min(r, Math.Min(gg, b));
                    if (mn >= 238 && mx <= 246 && mx - mn <= 3) gray++;
                    else if (mn >= 252) white++;
                    else other++;
                }
            series.Add((measured++, tileIdx, mask.Count(m => m), gray, white, other, vgray));
            if (tileIdx == dump && pic is not null)
            {
                // tone curve: for neutral pixels, tile-layer grey (exact RGB) -> what the video picture shows there
                var buckets = new List<int>[256];
                for (var y = 0; y < Math.Min(h, pic.H); y += 3)
                    for (var x = 0; x < w; x += 3)
                    {
                        var o = (y * w + x) * 3;
                        int tr = img[o], tg = img[o + 1], tb = img[o + 2];
                        if (Math.Max(tr, Math.Max(tg, tb)) - Math.Min(tr, Math.Min(tg, tb)) > 2) continue;
                        var (vr, vg, vb) = pic.Rgb(x, y);
                        if (Math.Max(vr, Math.Max(vg, vb)) - Math.Min(vr, Math.Min(vg, vb)) > 6) continue;
                        (buckets[tg] ??= new List<int>()).Add(vg);
                    }
                Console.WriteLine("tone curve (tile grey -> video grey, median, n):");
                foreach (var v in new[] { 100, 150, 180, 200, 210, 220, 225, 230, 235, 238, 240, 242, 244, 246, 248, 250, 252, 254, 255 })
                    if (buckets[v] is { Count: > 20 } l) { l.Sort(); Console.WriteLine($"  {v,3} -> {l[l.Count / 2],3}   (n={l.Count})"); }
            }
            if (tileIdx == dump) DumpPng(Path.ChangeExtension(Environment.GetEnvironmentVariable("REPLAY_OUT") ?? "replay", "composite.png"), Path.ChangeExtension(Environment.GetEnvironmentVariable("REPLAY_OUT") ?? "replay", "video.png"), Path.ChangeExtension(Environment.GetEnvironmentVariable("REPLAY_OUT") ?? "replay", "tiles.png"), geo, mask, img, pic, w, h);
        }
        if (series.Count == 0) { Console.WriteLine("nothing to measure"); return 1; }
        var sorted = series.Select(s => s.gray).OrderBy(v => v).ToList();
        var median = sorted[sorted.Count / 2];
        Console.WriteLine($"sampled {series.Count} frames; light-grey samples: median {median}, min {sorted[0]}, max {sorted[^1]}");
        var low = series.Where(s => s.gray < median * 0.6).ToList();
        Console.WriteLine($"frames with grey < 60% of median: {low.Count} ({100.0 * low.Count / series.Count:0.0}%)");
        Console.WriteLine("  tileFrame  maskTiles  grey  white  other  videoPicGrey");
        var every = Math.Max(1, series.Count / 40);
        foreach (var s in series.Where((_, i) => i % every == 0))
            Console.WriteLine($"  {s.tf,8}  {s.shown,9}  {s.gray,5}  {s.white,5}  {s.other,5}  {s.vgray,5}{(s.gray < median * 0.6 ? "   <-- grey missing" : "")}");
        return 0;
    }

    private static void DumpPng(string comp, string vid, string tiles, TileGeometry geo, bool[] mask, byte[] img, DecodeCheck.Pic? pic, int w, int h)
    {
        using var c = new System.Drawing.Bitmap(w / 2, h / 2);
        using var v = new System.Drawing.Bitmap(w / 2, h / 2);
        using var t = new System.Drawing.Bitmap(w / 2, h / 2);
        for (var y = 0; y < h / 2; y++)
            for (var x = 0; x < w / 2; x++)
            {
                var sx = x * 2; var sy = y * 2;
                var o = (sy * w + sx) * 3;
                var tr = System.Drawing.Color.FromArgb(img[o], img[o + 1], img[o + 2]);
                var vr = pic is not null ? pic.Rgb(sx, Math.Min(sy, pic.H - 1)) : (0, 0, 0);
                var vc = System.Drawing.Color.FromArgb(vr.Item1, vr.Item2, vr.Item3);
                var ti = (sy / geo.TilePixels) * geo.TilesX + sx / geo.TilePixels;
                t.SetPixel(x, y, tr); v.SetPixel(x, y, vc);
                c.SetPixel(x, y, mask[ti] ? vc : tr);
            }
        c.Save(comp); v.Save(vid); t.Save(tiles);
        Console.WriteLine($"dumped {comp}");
    }

    private static void Apply(byte[] p, ref TileGeometry? g, ref byte[] img, ref bool[] mask, ref int w, ref int h)
    {
        var o = 0;
        uint U32() { var v = BitConverter.ToUInt32(p, o); o += 4; return v; }
        ushort U16() { var v = BitConverter.ToUInt16(p, o); o += 2; return v; }
        U32();
        var fw = U16();
        var fh = U16();
        o += 1;                                                  // tileBlocks (the geometry derives it)
        var nChunks = p[o++];
        var nRuns = U16();
        if (g is null || w != fw || h != fh)
        {
            w = fw; h = fh; g = new TileGeometry(fw, fh);
            img = new byte[w * h * 3];
            mask = new bool[g.Value.TileCount];
        }
        var geo = g.Value;
        var runs = new List<TileRun>(nRuns);
        for (var i = 0; i < nRuns; i++)
        {
            var row = U16(); var first = U16(); var count = U16(); var fmt = (TileFormat)p[o]; o += 2;
            runs.Add(new TileRun(row, first, count, fmt));
        }
        var chunks = new List<(int raw, int lz4)>();
        for (var i = 0; i < nChunks; i++) chunks.Add(((int)U32(), (int)U32()));
        while (o % 16 != 0) o++;
        var data = new byte[chunks.Sum(c => c.raw)];
        var dOff = 0;
        foreach (var (raw, lz4) in chunks)
        {
            if (lz4 == 0) { Buffer.BlockCopy(p, o, data, dOff, raw); o += raw; }
            else { Lz4.Decompress(new ReadOnlySpan<byte>(p, o, lz4), new Span<byte>(data, dOff, raw)); o += lz4; }
            dOff += raw;
        }
        var d = 0;
        var px = new int[48];
        foreach (var run in runs)
        {
            for (var t = 0; t < run.Count; t++) mask[run.Row * geo.TilesX + run.First + t] = run.Format == TileFormat.Video;
            if (run.Format == TileFormat.Video) continue;
            var (bw, bh) = run.Blocks(geo);
            for (var by = 0; by < bh; by++)
                for (var bx = 0; bx < bw; bx++)
                {
                    if (run.Format == TileFormat.Bc7) { Bc7(data, d, px); d += 16; }
                    else { Bc1(data, d, px); d += 8; }
                    var absBx = run.First * geo.TileBlocks + bx;
                    var absBy = run.Row * geo.TileBlocks + by;
                    for (var i = 0; i < 16; i++)
                    {
                        var x = absBx * 4 + (i & 3);
                        var y = absBy * 4 + (i >> 2);
                        if (x >= w || y >= h) continue;
                        var dst = (y * w + x) * 3;
                        img[dst] = (byte)px[i * 3]; img[dst + 1] = (byte)px[i * 3 + 1]; img[dst + 2] = (byte)px[i * 3 + 2];
                    }
                }
        }
    }

    private static uint Bits(byte[] d, int offset, ref int pos, int n)
    {
        uint v = 0;
        for (var i = 0; i < n; i++, pos++) v |= (uint)((d[offset + (pos >> 3)] >> (pos & 7)) & 1) << i;
        return v;
    }

    private static void Bc7(byte[] d, int offset, Span<int> rgb)
    {
        var pos = 0;
        Bits(d, offset, ref pos, 7);                             // mode 6
        var q = new int[8];
        for (var i = 0; i < 8; i++) q[i] = (int)Bits(d, offset, ref pos, 7);
        var p0 = (int)Bits(d, offset, ref pos, 1);
        var p1 = (int)Bits(d, offset, ref pos, 1);
        int[] e0 = [(q[0] << 1) | p0, (q[2] << 1) | p0, (q[4] << 1) | p0];
        int[] e1 = [(q[1] << 1) | p1, (q[3] << 1) | p1, (q[5] << 1) | p1];
        for (var i = 0; i < 16; i++)
        {
            var idx = (int)Bits(d, offset, ref pos, i == 0 ? 3 : 4);
            var wt = Weights[idx];
            for (var c = 0; c < 3; c++) rgb[i * 3 + c] = ((64 - wt) * e0[c] + wt * e1[c] + 32) >> 6;
        }
    }

    private static int[] Unpack565(int v)
    {
        int r = (v >> 11) & 31, g = (v >> 5) & 63, b = v & 31;
        return [(r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)];
    }

    private static void Bc1(byte[] d, int offset, Span<int> rgb)
    {
        var c0 = d[offset] | (d[offset + 1] << 8);
        var c1 = d[offset + 2] | (d[offset + 3] << 8);
        var bits = (uint)(d[offset + 4] | (d[offset + 5] << 8) | (d[offset + 6] << 16) | (d[offset + 7] << 24));
        var e0 = Unpack565(c0);
        var e1 = Unpack565(c1);
        var pal = new int[4][];
        pal[0] = e0; pal[1] = e1; pal[2] = new int[3]; pal[3] = new int[3];
        for (var c = 0; c < 3; c++)
        {
            pal[2][c] = ((64 - 21) * e0[c] + 21 * e1[c] + 32) >> 6;
            pal[3][c] = ((64 - 43) * e0[c] + 43 * e1[c] + 32) >> 6;
        }
        for (var i = 0; i < 16; i++)
        {
            var k = (int)((bits >> (2 * i)) & 3);
            for (var c = 0; c < 3; c++) rgb[i * 3 + c] = pal[k][c];
        }
    }
}
