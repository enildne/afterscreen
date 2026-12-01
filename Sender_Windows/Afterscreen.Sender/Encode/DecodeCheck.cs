using System.Runtime.InteropServices;
using Afterscreen.Protocol;
using SharpGen.Runtime;
using Vortice.MediaFoundation;

namespace Afterscreen.Sender.Encode;

/// <summary>
/// Diagnostic (<c>decode-check</c>): encodes a page-like picture (white, light-grey chip, black text, a coloured chip) with
/// the real encoder, decodes the bitstream with the Windows HEVC decoder, and prints what each area came back as. A grey
/// chip that decodes as white is what makes the YouTube view-count box vanish while scrolling.
/// </summary>
internal static class DecodeCheck
{
    private const int W = 2880, H = 1620;

    private static byte[] Page(int scrollY, int grey)
    {
        var px = new byte[W * H * 4];
        Array.Fill(px, (byte)255);
        void Rect(int x0, int y0, int x1, int y1, byte r, byte g, byte b)
        {
            for (var y = Math.Max(0, y0 - scrollY); y < Math.Min(H, y1 - scrollY); y++)
                for (var x = x0; x < x1; x++)
                {
                    var i = (y * W + x) * 4;
                    px[i] = b; px[i + 1] = g; px[i + 2] = r; px[i + 3] = 255;
                }
        }
        Rect(200, 300, 800, 380, (byte)grey, (byte)grey, (byte)grey);                 // grey chip
        for (var k = 0; k < 8; k++) Rect(220 + k * 60, 320, 250 + k * 60, 360, 0, 0, 0);     // "text" on the chip
        Rect(1000, 300, 1600, 380, 225, 235, 255);                                        // light blue chip
        Rect(200, 600, 800, 680, 200, 200, 200);                                          // darker grey chip
        Rect(1000, 600, 1600, 680, 255, 255, 255);                                        // white on white
        for (var k = 0; k < 40; k++) Rect(200, 900 + k * 12, 200 + (k * 97) % 1200, 904 + k * 12, 30, 30, 30);   // text lines
        return px;
    }

    // Dense text page scrolling at 60fps: grey chips (document coordinates) must stay grey in every decoded frame.
    private static readonly (int x0, int y0, int x1, int y1)[] Chips =
        Enumerable.Range(0, 24).Select(k => (200 + (k % 3) * 800, 200 + k * 260, 520 + (k % 3) * 800, 260 + k * 260)).ToArray();

    private static byte[] DensePage(int scrollY, int grey)
    {
        var px = new byte[W * H * 4];
        Array.Fill(px, (byte)255);
        void Rect(int x0, int y0, int x1, int y1, byte v, byte g2, byte b2)
        {
            for (var y = Math.Max(0, y0 - scrollY); y < Math.Min(H, y1 - scrollY); y++)
                for (var x = Math.Max(0, x0); x < Math.Min(W, x1); x++)
                {
                    var i = (y * W + x) * 4; px[i] = b2; px[i + 1] = g2; px[i + 2] = v; px[i + 3] = 255;
                }
        }
        var rnd = new Random(7);
        for (var line = 0; line < 400; line++)                                      // text: many short dark runs
        {
            var y = 60 + line * 16;
            for (var x = 40; x < W - 40;)
            {
                var run = 4 + rnd.Next(14); var gap = 3 + rnd.Next(7);
                if (rnd.Next(10) > 1) Rect(x, y, x + run, y + 8, (byte)rnd.Next(10, 90), (byte)rnd.Next(10, 90), (byte)rnd.Next(10, 90));
                x += run + gap;
            }
        }
        foreach (var c in Chips) Rect(c.x0, c.y0, c.x1, c.y1, (byte)grey, (byte)grey, (byte)grey);
        foreach (var c in Chips) for (var k = 0; k < 4; k++) Rect(c.x0 + 20 + k * 70, c.y0 + 14, c.x0 + 60 + k * 70, c.y0 + 46, 0, 0, 0);
        return px;
    }

    private static int RunScroll(int grey, bool ten)
    {
        var step = int.TryParse(Environment.GetEnvironmentVariable("AFTERSCREEN_CHECK_STEP"), out var sv) ? sv : 30;
        var n = int.TryParse(Environment.GetEnvironmentVariable("AFTERSCREEN_CHECK_FRAMES"), out var nv) ? nv : 60;
        var prefer = GpuAdapters.PreferForCapture();
        var layer = new VideoLayer { Codec = VideoCodec.hevc, Pixels = new PixelSize(W, H), Bitrate = 200_000_000, TenBit = ten };
        using var d3d = D3dEncodeDevice.TryCreate(prefer);
        using var enc = MfH264Encoder.TryCreate(layer, 60, prefer, d3d);
        if (enc is null) { Console.WriteLine("encoder unavailable"); return 1; }
        Console.WriteLine($"encoder: {enc.BackendName} tenBit={ten} dense scroll step={step}px frames={n} chip grey={grey}");
        var frames = new List<EncodedVideoFrame>();
        var scrolls = new List<int>();
        for (var i = 0; i < n; i++)
        {
            var f = enc.Encode(DensePage(i * step, grey), W, H, forceKeyframe: i == 0);
            if (f is not null) { frames.Add(f); scrolls.Add(i * step); }
        }
        for (var k = 0; k < 30; k++)
        {
            var f = enc.PollOutput(50);
            if (f is not null) { frames.Add(f); scrolls.Add(-1); }
        }
        var mb = frames.Sum(f => (long)f.Avcc.Length) * 8 / 1e6;
        Console.WriteLine($"outputs {frames.Count}/{n}; avg {frames.Average(f => f.Avcc.Length) / 1024:0} KB/frame ({mb / n * 60:0} Mbps at 60fps); max {frames.Max(f => f.Avcc.Length) / 1024} KB");
        MediaFactory.MFStartup(true).CheckError();
        var dec = Decode(frames, ten);
        Console.WriteLine($"decoded {dec.Count}");
        var worst = 0; var sumDev = 0.0; var cnt = 0; var vanished = 0; var total = 0;
        for (var i = 0; i < dec.Count; i++)
        {
            var sc = i < n ? i * step : (n - 1) * step;                       // frame i shows input i (order preserved)
            var frameDev = 0.0; var m = 0;
            foreach (var c in Chips)
            {
                var cy = (c.y0 + c.y1) / 2 - sc; var cx = c.x1 - 30;           // right end of the chip: away from the black text
                if (cy < 8 || cy > H - 8) continue;
                var (r, g, b) = dec[i].Rgb(cx, cy);
                var dev = Math.Abs(r - grey);
                frameDev += dev; m++; total++;
                if (dev > 6) vanished++;
                worst = Math.Max(worst, dev);
            }
            if (m > 0) { sumDev += frameDev / m; cnt++; if (i % 6 == 0) Console.WriteLine($"  frame {i,3} ({frames[Math.Min(i, frames.Count - 1)].Avcc.Length / 1024} KB): chip mean deviation {frameDev / m:0.0}"); }
        }
        Console.WriteLine($"grey chips: mean deviation {sumDev / Math.Max(1, cnt):0.00}, worst {worst} levels, {vanished}/{total} chip samples off by more than 6 levels");
        return 0;
    }

    public static int Run()
    {
        if (Environment.GetEnvironmentVariable("AFTERSCREEN_CHECK_SCROLL") == "1")
            return RunScroll(int.TryParse(Environment.GetEnvironmentVariable("AFTERSCREEN_CHECK_GREY"), out var g0) ? g0 : 242,
                Environment.GetEnvironmentVariable("AFTERSCREEN_TENBIT") != "0");
        var grey = int.TryParse(Environment.GetEnvironmentVariable("AFTERSCREEN_CHECK_GREY"), out var gv) ? gv : 242;
        var prefer = GpuAdapters.PreferForCapture();
        var layer = new VideoLayer
        {
            Codec = VideoCodec.hevc,
            Pixels = new PixelSize(W, H),
            Bitrate = 200_000_000,
            TenBit = Environment.GetEnvironmentVariable("AFTERSCREEN_TENBIT") != "0",
        };
        using var d3d = D3dEncodeDevice.TryCreate(prefer);
        using var enc = MfH264Encoder.TryCreate(layer, 60, prefer, d3d);
        if (enc is null) { Console.WriteLine("encoder unavailable"); return 1; }
        Console.WriteLine($"encoder: {enc.BackendName}   tenBit={layer.TenBit}   chip grey={grey}");

        var pics = new[] { Page(0, grey), Page(0, grey), Page(0, grey), Page(40, grey), Page(40, grey), Page(40, grey), Page(80, grey), Page(80, grey) };
        var frames = new List<EncodedVideoFrame>();
        var tries = 0;
        for (var i = 0; i < pics.Length; i++)
        {
            var f = enc.Encode(pics[i], W, H, forceKeyframe: i == 0);
            if (f is not null) frames.Add(f);
            tries++;
        }
        for (var k = 0; k < 20; k++)                      // collect what the async encoder still owes
        {
            var f = enc.PollOutput(50);
            if (f is not null) frames.Add(f);
        }
        Console.WriteLine($"encoded outputs: {frames.Count} (from {tries} inputs); bytes " + string.Join(",", frames.Select(f => f.Avcc.Length)));
        if (frames.Count == 0) return 1;

        MediaFactory.MFStartup(true).CheckError();
        var decoded = Decode(frames, layer.TenBit);
        if (decoded.Count == 0) { Console.WriteLine("decoder produced no frame"); return 1; }

        // Source scroll offset per decoded frame is unknown with async lag; report the last decoded frame vs the page
        // it most plausibly shows (frames carry 0/40/80 scroll) by trying all three and taking the closest.
        var d = decoded[^1];
        Console.WriteLine($"decoded frames: {decoded.Count}, picture {d.W}x{d.H} stride {d.Stride}");
        foreach (var scroll in new[] { 0, 40, 80 })
        {
            var src = Page(scroll, grey);
            double err = 0; var n = 0;
            for (var y = 0; y < Math.Min(H, d.H); y += 8)
                for (var x = 0; x < W; x += 8) { var (r, g, b) = d.Rgb(x, y); var i = (y * W + x) * 4; err += Math.Abs(r - src[i + 2]) + Math.Abs(g - src[i + 1]) + Math.Abs(b - src[i]); n++; }
            Console.WriteLine($"  scroll={scroll}: mean abs RGB error {err / n / 3:0.00}");
        }
        var best = new[] { 0, 40, 80 }.OrderBy(s =>
        {
            var src = Page(s, grey); double e = 0;
            for (var y = 0; y < Math.Min(H, d.H); y += 16) for (var x = 0; x < W; x += 16) { var (r, g, b) = d.Rgb(x, y); var i = (y * W + x) * 4; e += Math.Abs(r - src[i + 2]) + Math.Abs(g - src[i + 1]) + Math.Abs(b - src[i]); }
            return e;
        }).First();
        var sp = Page(best, grey);
        Console.WriteLine($"compared against scroll={best}: area, source RGB -> decoded RGB");
        void Probe(string name, int x, int y)
        {
            var yy = y - 0;
            var i = (yy * W + x) * 4;
            var (r, g, b) = d.Rgb(x, yy);
            Console.WriteLine($"  {name,-22} ({x},{y})  src {sp[i + 2],3},{sp[i + 1],3},{sp[i],3}  ->  dec {r,3},{g,3},{b,3}   diff {r - sp[i + 2],4},{g - sp[i + 1],4},{b - sp[i],4}");
        }
        Probe("page white", 100, 100);
        Probe("grey chip", 210, 340 - best);
        Probe("grey chip (right)", 780, 340 - best);
        Probe("light blue chip", 1010, 340 - best);
        Probe("darker grey chip", 210, 640 - best);
        Probe("white on white", 1010, 640 - best);
        Probe("black text on chip", 235, 340 - best);
        return 0;
    }

    internal sealed class Pic
    {
        public int W, H, Stride; public bool Ten; public byte[] Data = Array.Empty<byte>();
        public (int r, int g, int b) Rgb(int x, int y)
        {
            double Y, Cb, Cr;
            var bytes = Ten ? 2 : 1;
            int S(int row, int col) { var o = row * Stride + col * bytes; return Ten ? (Data[o] | Data[o + 1] << 8) >> 6 : Data[o]; }
            var maxv = Ten ? 1023.0 : 255.0; var sh = Ten ? 4.0 : 1.0;
            Y = S(y, x); var cx = x & ~1; var cy = H + y / 2;
            Cb = S(cy, cx); Cr = S(cy, cx + 1);
            var yn = (Y - 16 * sh) / (219 * sh); var cb = (Cb - 128 * sh) / (224 * sh); var cr = (Cr - 128 * sh) / (224 * sh);
            var r = yn + 1.5748 * cr; var g = yn - 0.1873 * cb - 0.4681 * cr; var b = yn + 1.8556 * cb;
            int C(double v) => (int)Math.Round(Math.Clamp(v, 0, 1) * 255);
            _ = maxv;
            return (C(r), C(g), C(b));
        }
    }

    private static byte[] AnnexB(EncodedVideoFrame f)
    {
        var o = new List<byte>(f.Avcc.Length + 200);
        void Sc() { o.Add(0); o.Add(0); o.Add(0); o.Add(1); }
        if (f.ParameterSets is { } sets)
            foreach (var s in sets) { Sc(); o.AddRange(s); }
        var i = 0;
        while (i + 4 <= f.Avcc.Length)
        {
            var len = f.Avcc[i] << 24 | f.Avcc[i + 1] << 16 | f.Avcc[i + 2] << 8 | f.Avcc[i + 3];
            i += 4;
            if (len <= 0 || i + len > f.Avcc.Length) break;
            Sc(); for (var k = 0; k < len; k++) o.Add(f.Avcc[i + k]);
            i += len;
        }
        return o.ToArray();
    }

    internal static List<Pic> Decode(List<EncodedVideoFrame> frames, bool ten)
    {
        var result = new List<Pic>();
        var info = new RegisterTypeInfo { GuidMajorType = MediaTypeGuids.Video, GuidSubtype = VideoFormatGuids.Hevc };
        using var acts = MediaFactory.MFTEnumEx(TransformCategoryGuids.VideoDecoder,
            (uint)(EnumFlag.EnumFlagSyncmft | EnumFlag.EnumFlagSortandfilter), info, null);
        IMFTransform? dec = null;
        foreach (var a in acts)
        {
            try
            {
                var name = a.GetAllocatedString(TransformAttributeKeys.MftFriendlyNameAttribute);
                dec = a.ActivateObject<IMFTransform>();
                Console.WriteLine($"decoder: {name}");
                break;
            }
            catch (Exception ex) { Console.WriteLine("decoder activate failed: " + ex.Message); }
        }
        if (dec is null) { Console.WriteLine("no HEVC decoder MFT"); return result; }
        using (dec)
        {
            using (var t = MediaFactory.MFCreateMediaType())
            {
                t.Set(MediaTypeAttributeKeys.MajorType, MediaTypeGuids.Video);
                t.Set(MediaTypeAttributeKeys.Subtype, VideoFormatGuids.Hevc);
                t.Set(MediaTypeAttributeKeys.FrameSize, ((ulong)W << 32) | (uint)H);
                dec.SetInputType(0, t, 0);
            }
            bool SetOut()
            {
                for (var i = 0; i < 12; i++)
                {
                    IMFMediaType? av = null;
                    try { av = dec.GetOutputAvailableType(0, i); } catch { break; }
                    using (av)
                    {
                        var sub = av.GetGUID(MediaTypeAttributeKeys.Subtype);
                        if (sub == (ten ? VideoFormatGuids.P010 : VideoFormatGuids.NV12))
                        { dec.SetOutputType(0, av, 0); return true; }
                    }
                }
                return false;
            }
            if (!SetOut()) { Console.WriteLine("decoder has no matching output type"); return result; }
            dec.ProcessMessage(TMessageType.MessageNotifyBeginStreaming, UIntPtr.Zero);
            dec.ProcessMessage(TMessageType.MessageNotifyStartOfStream, UIntPtr.Zero);

            foreach (var f in frames)
            {
                var bytes = AnnexB(f);
                var sample = MediaFactory.MFCreateSample();
                var buf = MediaFactory.MFCreateMemoryBuffer(bytes.Length);
                buf.Lock(out var ptr, out _, out _);
                Marshal.Copy(bytes, 0, ptr, bytes.Length);
                buf.Unlock();
                buf.CurrentLength = bytes.Length;
                sample.AddBuffer(buf);
                sample.SampleTime = result.Count * 166666L; sample.SampleDuration = 166666L;
                try { dec.ProcessInput(0, sample, 0); }
                catch (Exception ex) { Console.WriteLine("ProcessInput: " + ex.Message); }
                sample.Dispose(); buf.Dispose();
                Pull(dec, result, ten, SetOut);
            }
            dec.ProcessMessage(TMessageType.MessageCommandDrain, UIntPtr.Zero);
            Pull(dec, result, ten, SetOut);
        }
        return result;
    }

    private static void Pull(IMFTransform dec, List<Pic> result, bool ten, Func<bool> setOut)
    {
        for (var guard = 0; guard < 16; guard++)
        {
            var sinfo = dec.GetOutputStreamInfo(0);
            var size = Math.Max((int)sinfo.Size, W * H * (ten ? 4 : 2));
            var own = MediaFactory.MFCreateSample();
            var ob = MediaFactory.MFCreateMemoryBuffer(size);
            own.AddBuffer(ob);
            var od = new OutputDataBuffer { StreamID = 0, Sample = own, Status = 0 };
            var hr = dec.ProcessOutput(ProcessOutputFlags.None, 1, ref od, out _);
            if (hr.Failure)
            {
                own.Dispose(); ob.Dispose();
                if (hr == Vortice.MediaFoundation.ResultCode.TransformStreamChange) { setOut(); continue; }
                return;                                           // NEED_MORE_INPUT
            }
            var smp = od.Sample ?? own;
            using var contig = smp.ConvertToContiguousBuffer();
            contig.Lock(out var p, out _, out var len);
            var data = new byte[len];
            Marshal.Copy(p, data, 0, len);
            contig.Unlock();
            int w = W, h = H, stride = 0;
            using (var ot = dec.GetOutputCurrentType(0))
            {
                var fs = ot.GetUInt64(MediaTypeAttributeKeys.FrameSize);
                w = (int)(fs >> 32); h = (int)(fs & 0xFFFFFFFF);
                try { stride = Math.Abs((int)ot.GetUInt32(MediaTypeAttributeKeys.DefaultStride)); } catch { /* absent */ }
            }
            if (stride == 0) stride = w * (ten ? 2 : 1);
            result.Add(new Pic { W = w, H = h, Stride = stride, Ten = ten, Data = data });
            if (!ReferenceEquals(smp, own)) smp.Dispose();
            own.Dispose(); ob.Dispose();
        }
    }
}
