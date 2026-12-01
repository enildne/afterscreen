namespace Afterscreen.Sender.Encode;

/// <summary>
/// HEVC SPS conformance-window repair. The Microsoft HEVC DX12 encoder (NVIDIA path) codes 2880x1620 as 2880x1632 but
/// writes conf_win_bottom_offset = 12 instead of 6 (the offset is in chroma units of 2 luma rows), so a decoder shows
/// 1608 rows. The receiver then scales/aligns the video layer against 1620-row tiles and moving tiles shift by up to
/// 12 px. <see cref="FixConformanceWindow"/> rewrites the offsets from the coded size and the size we asked for.
/// </summary>
internal static class HevcSps
{
    /// <summary>Coded size and conformance window of an SPS NAL (2-byte header included); false when unparsable.</summary>
    internal static bool TryRead(byte[] nal, out int codedW, out int codedH, out int[]? offsets, out int chromaFormat)
    {
        codedW = codedH = chromaFormat = 0;
        offsets = null;
        return Parse(nal, out _, out codedW, out codedH, out offsets, out chromaFormat, out _, out _, out _);
    }

    /// <summary>
    /// Returns <paramref name="spsNal"/> with the conformance window set to codedSize − visibleSize, or the same array
    /// when it already is (or the SPS is not one we can parse, e.g. with sub-layers).
    /// </summary>
    internal static byte[] FixConformanceWindow(byte[] spsNal, int visibleW, int visibleH)
    {
        if (visibleW <= 0 || visibleH <= 0 || spsNal.Length < 16 || ((spsNal[0] >> 1) & 0x3F) != 33)
            return spsNal;
        if (!Parse(spsNal, out var bits, out var w, out var h, out var offs, out var chroma,
                out var flagPos, out var afterWindow, out var lastOne))
            return spsNal;

        var subW = chroma is 1 or 2 ? 2 : 1;
        var subH = chroma == 1 ? 2 : 1;
        var dw = w - visibleW;
        var dh = h - visibleH;
        if (dw < 0 || dh < 0 || dw % subW != 0 || dh % subH != 0)
            return spsNal;
        var want = new[] { 0, dw / subW, 0, dh / subH };      // left, right, top, bottom
        var have = offs ?? new[] { 0, 0, 0, 0 };
        if (want.SequenceEqual(have) && (offs is not null || (dw == 0 && dh == 0)))
            return spsNal;

        var o = new List<bool>(bits.Count + 16);
        for (var i = 0; i < flagPos; i++) o.Add(bits[i]);
        var needWindow = dw != 0 || dh != 0;
        o.Add(needWindow);
        if (needWindow)
            foreach (var v in want) WriteUe(o, v);
        for (var i = afterWindow; i < lastOne; i++) o.Add(bits[i]);
        o.Add(true);                                           // rbsp_stop_one_bit
        while (o.Count % 8 != 0) o.Add(false);

        var rbsp = new byte[o.Count / 8];
        for (var i = 0; i < o.Count; i++)
            if (o[i]) rbsp[i >> 3] |= (byte)(0x80 >> (i & 7));

        var res = new List<byte>(rbsp.Length + 8) { spsNal[0], spsNal[1] };
        var zeros = 0;
        foreach (var b in rbsp)
        {
            if (zeros >= 2 && b <= 3) { res.Add(3); zeros = 0; }
            res.Add(b);
            zeros = b == 0 ? zeros + 1 : 0;
        }
        return res.ToArray();
    }


    private static bool Parse(byte[] nal, out List<bool> bits, out int codedW, out int codedH, out int[]? offsets,
        out int chromaFormat, out int flagPos, out int afterWindow, out int lastOne)
    {
        var bl = new List<bool>();
        bits = bl;
        codedW = codedH = chromaFormat = flagPos = afterWindow = lastOne = 0;
        offsets = null;
        if (nal.Length < 16) return false;
        var zeros = 0;
        for (var i = 2; i < nal.Length; i++)
        {
            var b = nal[i];
            if (zeros >= 2 && b == 3) { zeros = 0; continue; }  // emulation prevention
            zeros = b == 0 ? zeros + 1 : 0;
            for (var k = 7; k >= 0; k--) bl.Add(((b >> k) & 1) != 0);
        }
        var last = bl.LastIndexOf(true);
        lastOne = last;
        if (last < 0) return false;

        var pos = 0;
        bool Fail() => false;
        int U(int n)
        {
            var v = 0;
            for (var i = 0; i < n; i++) v = (v << 1) | (pos < bl.Count && bl[pos++] ? 1 : 0);
            return v;
        }
        int Ue()
        {
            var z = 0;
            while (pos < bl.Count && !bl[pos]) { z++; pos++; if (z > 31) return -1; }
            pos++;
            return (int)((1L << z) - 1 + (z > 0 ? U(z) : 0));
        }

        U(4);                                   // sps_video_parameter_set_id
        var maxSub = U(3);                      // sps_max_sub_layers_minus1
        U(1);                                   // temporal_id_nesting
        if (maxSub != 0) return Fail();         // sub-layer profile syntax not handled
        pos += 2 + 1 + 5 + 32 + 48 + 8;         // profile_tier_level(1, 0)
        Ue();                                   // sps_seq_parameter_set_id
        chromaFormat = Ue();
        if (chromaFormat == 3) U(1);
        codedW = Ue();
        codedH = Ue();
        if (codedW <= 0 || codedH <= 0 || chromaFormat is < 0 or > 3) return Fail();
        flagPos = pos;
        if (U(1) == 1)
        {
            offsets = new[] { Ue(), Ue(), Ue(), Ue() };
            if (offsets.Any(v => v < 0)) return Fail();
        }
        afterWindow = pos;
        return pos <= last;
    }

    private static void WriteUe(List<bool> o, int v)
    {
        var x = (long)v + 1;
        var n = 0;
        while ((x >> (n + 1)) != 0) n++;
        for (var i = 0; i < n; i++) o.Add(false);
        for (var i = n; i >= 0; i--) o.Add(((x >> i) & 1) != 0);
    }
}
