using Afterscreen.Sender.Capture;
using Afterscreen.Sender.Encode;
using Vortice.Direct3D11;
using Vortice.DXGI;
using Xunit;
using Xunit.Abstractions;

namespace Afterscreen.Sender.Tests;

/// <summary>
/// The zero-copy VideoProcessor must produce the same YUV as the shader/CPU converter (BT.709 video range): the
/// receiver decodes video as BT.709, tiles are exact RGB, and any difference shows as boxes (white skies most).
/// </summary>
public class VideoProcessorColorTests
{
    private readonly ITestOutputHelper _out;
    public VideoProcessorColorTests(ITestOutputHelper o) => _out = o;

    /// <summary>Every hardware adapter: drivers pick different VideoProcessor defaults (NVIDIA full range, Intel video range).</summary>
    private static IEnumerable<GpuAdapterInfo> HwAdapters() => GpuAdapters.List().Where(a => a.IsHardware);

    private static byte[] Flat(int w, int h, byte b, byte g, byte r)
    {
        var px = new byte[w * h * 4];
        for (var i = 0; i < px.Length; i += 4) { px[i] = b; px[i + 1] = g; px[i + 2] = r; px[i + 3] = 255; }
        return px;
    }

    private static int[] ReadYUv(D3dEncodeDevice dev, ID3D11Texture2D tex, int w, int h, bool tenBit)
    {
        var desc = tex.Description;
        desc.Usage = ResourceUsage.Staging;
        desc.BindFlags = BindFlags.None;
        desc.CPUAccessFlags = CpuAccessFlags.Read;
        desc.MiscFlags = ResourceOptionFlags.None;
        using var staging = dev.Device.CreateTexture2D(desc);
        dev.Context.CopyResource(staging, tex);
        var m = dev.Context.Map(staging, 0, MapMode.Read, Vortice.Direct3D11.MapFlags.None);
        try
        {
            var bytes = tenBit ? 2 : 1;
            int Sample(int row, int col)
            {
                var o = row * (int)m.RowPitch + col * bytes;
                var lo = System.Runtime.InteropServices.Marshal.ReadByte(m.DataPointer, o);
                if (!tenBit) return lo;
                var hi = System.Runtime.InteropServices.Marshal.ReadByte(m.DataPointer, o + 1);
                return (lo | hi << 8) >> 6;
            }
            // Y at the centre, Cb/Cr of the first chroma pair of the centre row block.
            var y = Sample(h / 2, w / 2);
            var uvRow = h + (h / 2) / 2;
            var uvCol = (w / 2) & ~1;
            return new[] { y, Sample(uvRow, uvCol), Sample(uvRow, uvCol + 1) };
        }
        finally { dev.Context.Unmap(staging, 0); }
    }

    [Theory]
    [InlineData(false, 255, 255, 255)]   // white sky
    [InlineData(false, 0, 0, 0)]
    [InlineData(false, 200, 160, 90)]
    [InlineData(true, 255, 255, 255)]
    [InlineData(true, 0, 0, 0)]
    [InlineData(true, 200, 160, 90)]
    public void ZeroCopyMatchesCpuReference(bool tenBit, int b, int g, int r)
    {
        foreach (var adapter in HwAdapters()) Body(adapter, tenBit, b, g, r);
    }

    private void Body(GpuAdapterInfo adapter, bool tenBit, int b, int g, int r)
    {
        const int w = 256, h = 128;
        using var dev = D3dEncodeDevice.TryCreate(adapter);
        if (dev is null) return;                       // adapter without a D3D11 device
        using var vp = GpuVideoProcessorNv12.TryCreate(dev, w, h, w, h, tenBit);
        if (vp is null) return;                        // VideoProcessor not available here
        _out.WriteLine($"adapter: {adapter.Description}");
        using var frame = new GpuFrame(dev.Device, w, h);
        var bgra = Flat(w, h, (byte)b, (byte)g, (byte)r);
        frame.Upload(dev.Context, bgra);
        using var dst = GpuVideoProcessorNv12.CreateOutputTexture(dev.Device, w, h, tenBit);
        lock (dev.ContextLock) vp.Convert(frame, dst);
        var got = ReadYUv(dev, dst, w, h, tenBit);

        var cpu = new byte[tenBit ? w * h * 3 : w * h * 3 / 2];
        if (tenBit) MfH264Encoder.BgraToP010(bgra, w, h, cpu); else MfH264Encoder.BgraToNv12(bgra, w, h, cpu);
        int C(int idx) => tenBit ? (cpu[idx * 2] | cpu[idx * 2 + 1] << 8) >> 6 : cpu[idx];
        var yRef = C((h / 2) * w + w / 2);
        var uvBase = w * h + ((h / 2) / 2) * w + ((w / 2) & ~1);
        var want = new[] { yRef, C(uvBase), C(uvBase + 1) };
        _out.WriteLine($"tenBit={tenBit} rgb=({r},{g},{b}) VP Y/Cb/Cr = {string.Join("/", got)}   CPU = {string.Join("/", want)}");

        var tol = tenBit ? 16 : 4;
        for (var i = 0; i < 3; i++)
            Assert.True(Math.Abs(got[i] - want[i]) <= tol,
                $"comp {i}: VP {got[i]} vs CPU {want[i]} (tenBit={tenBit}, rgb={r},{g},{b}, {adapter.Description})");
    }

    private static (int[] y, int stride) ReadY(D3dEncodeDevice dev, ID3D11Texture2D tex, int w, int h, bool tenBit)
    {
        var desc = tex.Description;
        desc.Usage = ResourceUsage.Staging; desc.BindFlags = BindFlags.None;
        desc.CPUAccessFlags = CpuAccessFlags.Read; desc.MiscFlags = ResourceOptionFlags.None;
        using var staging = dev.Device.CreateTexture2D(desc);
        dev.Context.CopyResource(staging, tex);
        var m = dev.Context.Map(staging, 0, MapMode.Read, Vortice.Direct3D11.MapFlags.None);
        try
        {
            var bytes = tenBit ? 2 : 1;
            var y = new int[w * h];
            for (var r = 0; r < h; r++)
                for (var c = 0; c < w; c++)
                {
                    var o = r * (int)m.RowPitch + c * bytes;
                    var lo = System.Runtime.InteropServices.Marshal.ReadByte(m.DataPointer, o);
                    y[r * w + c] = tenBit ? (lo | System.Runtime.InteropServices.Marshal.ReadByte(m.DataPointer, o + 1) << 8) >> 6 : lo;
                }
            return (y, w);
        }
        finally { dev.Context.Unmap(staging, 0); }
    }

    /// <summary>Page-like content (white, light-grey chips, dark text): the VideoProcessor must not alter low-contrast greys.</summary>
    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void ZeroCopyKeepsLowContrastGreysOnPageContent(bool tenBit)
    {
        foreach (var adapter in HwAdapters()) PageBody(adapter, tenBit);
    }

    private void PageBody(GpuAdapterInfo adapter, bool tenBit)
    {
        const int w = 640, h = 360;
        using var dev = D3dEncodeDevice.TryCreate(adapter);
        if (dev is null) return;
        using var vp = GpuVideoProcessorNv12.TryCreate(dev, w, h, w, h, tenBit);
        if (vp is null) return;
        _out.WriteLine($"adapter: {adapter.Description}");
        var px = new byte[w * h * 4];
        Array.Fill(px, (byte)255);
        void Rect(int x0, int y0, int x1, int y1, byte v)
        {
            for (var y = y0; y < y1; y++) for (var x = x0; x < x1; x++) { var i = (y * w + x) * 4; px[i] = px[i + 1] = px[i + 2] = v; px[i + 3] = 255; }
        }
        var rnd = new Random(3);
        for (var line = 0; line < 20; line++)
            for (var x = 10; x < w - 10; x += 9) if (rnd.Next(4) > 0) Rect(x, 20 + line * 16, x + 5, 28 + line * 16, (byte)rnd.Next(10, 80));
        Rect(60, 120, 260, 160, 242);   // chips: the YouTube view-count grey and a darker one
        Rect(320, 120, 520, 160, 235);
        Rect(60, 220, 260, 260, 225);
        using var frame = new GpuFrame(dev.Device, w, h);
        frame.Upload(dev.Context, px);
        using var dst = GpuVideoProcessorNv12.CreateOutputTexture(dev.Device, w, h, tenBit);
        lock (dev.ContextLock) vp.Convert(frame, dst);
        var (y, _) = ReadY(dev, dst, w, h, tenBit);

        var cpu = new byte[tenBit ? w * h * 3 : w * h * 3 / 2];
        if (tenBit) MfH264Encoder.BgraToP010(px, w, h, cpu); else MfH264Encoder.BgraToNv12(px, w, h, cpu);
        int Ref(int idx) => tenBit ? (cpu[idx * 2] | cpu[idx * 2 + 1] << 8) >> 6 : cpu[idx];

        double sum = 0; var max = 0; var flat = 0;
        for (var i = 0; i < w * h; i++) { var d = Math.Abs(y[i] - Ref(i)); sum += d; max = Math.Max(max, d); }
        // inside the chips (away from edges) the VP luma must equal the CPU luma, whatever the driver does elsewhere
        foreach (var (cx, cy, g) in new[] { (160, 140, 242), (420, 140, 235), (160, 240, 225) })
        {
            var vpY = y[cy * w + cx]; var cpuY = Ref(cy * w + cx);
            _out.WriteLine($"tenBit={tenBit} chip grey {g}: VP Y {vpY}  CPU Y {cpuY}  (white would be {(tenBit ? 940 : 235)})");
            if (Math.Abs(vpY - cpuY) > (tenBit ? 8 : 2)) flat++;
        }
        _out.WriteLine($"tenBit={tenBit}: Y mean abs diff {sum / (w * h):0.000}, max {max}");
        Assert.True(flat == 0, $"{adapter.Description}: {flat} chip(s) differ from the CPU luma");
        // NVIDIA's 10-bit VP output sits ~4 codes (under one 8-bit level) above the CPU reference; full range would be ~100.
        Assert.True(sum / (w * h) < (tenBit ? 5.0 : 0.3), $"{adapter.Description}: mean Y diff {sum / (w * h)}");
    }
}
