using System.Runtime.InteropServices;
using SharpGen.Runtime;
using Vortice.MediaFoundation;

namespace Afterscreen.Sender.Encode;

/// <summary>Optional ICodecAPI tweaks (GOP / CBR / low-latency). Safe no-op when unsupported.</summary>
internal static class CodecApi
{
    private static readonly Guid RateControlMode = new("1c0608e9-370c-4710-8a58-cb6181c42423");
    private static readonly Guid MeanBitRate = new("f7222374-2144-4815-b550-a37f8e12ee52");
    private static readonly Guid GopSize = new("95f31b26-95a4-41aa-9303-246a7fc6eef1");
    private static readonly Guid LowLatency = new("9c27891a-ed7a-40e1-88e8-b22727a024ee");
    private static readonly Guid ForceKeyFrame = new("398c1b98-8353-475a-9ef2-8f265d260345");
    private static readonly Guid MfLowLatency = new("fe87c62a-70a5-11e0-b3f3-c60c1fea119e");
    /// <summary>CODECAPI_AVEncVideoEncodeQP — constant QP when RateControlMode is not CBR.</summary>
    private static readonly Guid EncodeQp = new("2cb5696b-23fb-4ce1-a0f9-ef5b90fd55ca");
    /// <summary>CODECAPI_AVEncCommonQuality — 0…100 quality knob on some MFTs.</summary>
    private static readonly Guid CommonQuality = new("fcbf57a3-7ea5-4b0c-9644-69b40c39c391");

    [ComImport]
    [Guid("901db4c7-31ce-41a2-85dc-8fa0bf41b8da")]
    [InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface ICodecAPI
    {
        [PreserveSig] int IsSupported(ref Guid api);
        [PreserveSig] int IsModifiable(ref Guid api);
        [PreserveSig] int GetParameterRange(ref Guid api, out object valueMin, out object valueMax, out object steppingDelta);
        [PreserveSig] int GetParameterValues(ref Guid api, out IntPtr values, out uint valuesCount);
        [PreserveSig] int GetDefaultValue(ref Guid api, out object value);
        [PreserveSig] int GetValue(ref Guid api, out object value);
        [PreserveSig] int SetValue(ref Guid api, ref object value);
    }

    /// <summary>
    /// True while the session runs on a wired link (Ethernet, Thunderbolt, USB, loopback). Quality mode has no bitrate
    /// ceiling: on Wi-Fi at about 0.1 Gbit/s a worst-case picture (the whole display replaced by detailed noise 60 times a
    /// second) pushed 92-111 Mbit/s, rtt to 44-50 ms and fps to 47, where CBR stayed smooth (rtt 11-14 ms, 67 fps);
    /// adjusting the quality value live did not help. Set from <see cref="Afterscreen.Sender.Encode.EncodeServices.NoteLink"/>.
    /// </summary>
    public static volatile bool QualityModeLink;

    /// <summary>
    /// Intel QSV only: quality-based rate control (eAVEncCommonRateControlMode_Quality = 3) with AVEncCommonQuality
    /// (default 100) instead of the MFT's CBR default. CBR spends about 85% of the bitrate target even on identical
    /// frames (measured: 170 of 200 Mbps on a static picture); quality mode spends what the picture needs (extend display
    /// with a 60 fps video window: 41 Mbit/s on the wire instead of 193, CPU 3.1% instead of 4.9%). There is no bitrate
    /// ceiling in this mode (MaxBitRate is not supported by the MFT). AFTERSCREEN_QSV_CBR=1 keeps the old CBR behaviour,
    /// AFTERSCREEN_QSV_QUALITY=0..100 changes the quality value. Falls back to CBR and says so if the MFT refuses.
    /// </summary>
    public static void ApplyIntelQuality(IMFTransform transform)
    {
        if (Environment.GetEnvironmentVariable("AFTERSCREEN_QSV_CBR") == "1") return;
        if (!QualityModeLink) return;   // slow or shared links keep CBR (see QualityModeLink)
        var quality = uint.TryParse(Environment.GetEnvironmentVariable("AFTERSCREEN_QSV_QUALITY"), out var q) && q <= 100 ? q : 100u;
        WithCodec(transform, codec =>
        {
            int Put(Guid id, uint value)
            {
                object boxed = value;
                try { return codec.SetValue(ref id, ref boxed); } catch (Exception ex) { return ex.HResult; }
            }
            var hrMode = Put(RateControlMode, 3u);
            var hrQuality = hrMode >= 0 ? Put(CommonQuality, quality) : hrMode;
            if (hrMode < 0 || hrQuality < 0)
            {
                Put(RateControlMode, 0u);   // back to CBR
                Console.WriteLine($"[qsv] quality mode refused (mode 0x{hrMode:X8}, quality 0x{hrQuality:X8}); staying on CBR");
            }
            else if (Reported.Add("qsv-quality"))
                Console.WriteLine($"[qsv] quality-based rate control, quality {quality}");
        });
    }

    public static void ApplyLowLatency(IMFTransform transform, int bitrate)
    {
        try { transform.Attributes.Set(MfLowLatency, true); }
        catch { /* optional */ }

        try { transform.Attributes.Set(TransformAttributeKeys.TransformAsyncUnlock, true); }
        catch { /* optional */ }

        WithCodec(transform, codec =>
        {
            // ICodecAPI properties are VT_UI4 — a boxed int (VT_I4) is rejected by Intel QSV with
            // E_INVALIDARG, which the old code swallowed: GOP size and ForceKeyFrame never applied.
            // RateControlMode is deliberately not set: every encoder keeps its own default (Intel QSV: CBR, which spends the
            // whole bitrate target). The old call used a wrong GUID and never reached the MFT; with the right GUID the old
            // value 1 (peak-constrained VBR) drops Intel QSV to ~4 Mbps, and forcing CBR would change NVIDIA/AMD behaviour.
            Set(codec, "MeanBitRate", MeanBitRate, (uint)bitrate);
            // Mac: MaxKeyFrameInterval = Int32.max - no periodic IDR (TCP is lossless); the receiver asks for a keyframe
            // (KeyRequest) and ForceKeyFrame answers it. (A 15-frame GOP here was a workaround for ForceKeyFrame not
            // working, which was a wrong GUID.)
            Set(codec, "GopSize", GopSize, 0x7FFFFFFFu);
            Set(codec, "LowLatency", LowLatency, true);
        });
    }

    /// <summary>Changes the target bitrate of a running encoder (CODECAPI_AVEncCommonMeanBitRate); false when it refuses.</summary>
    public static bool SetBitrate(IMFTransform transform, int bitsPerSecond)
    {
        var ok = false;
        WithCodec(transform, codec =>
        {
            var api = MeanBitRate;
            object value = (uint)bitsPerSecond;
            int hr;
            try { hr = codec.SetValue(ref api, ref value); }
            catch (Exception ex) { hr = ex.HResult; }
            ok = hr >= 0;
        });
        return ok;
    }

    /// <summary>Ask the MFT for an IDR on the next encoded sample (CODECAPI_AVEncVideoForceKeyFrame).</summary>
    public static void RequestKeyframe(IMFTransform transform) =>
        WithCodec(transform, codec => Set(codec, "ForceKeyFrame", ForceKeyFrame, 1u));

    /// <summary>Try constant QP (lower = higher quality). False when the MFT rejects it.</summary>
    public static bool SetEncodeQp(IMFTransform transform, uint qp)
    {
        var ok = false;
        WithCodec(transform, codec =>
        {
            var api = EncodeQp;
            object value = qp;
            int hr;
            try { hr = codec.SetValue(ref api, ref value); }
            catch (Exception ex) { hr = ex.HResult; }
            ok = hr >= 0;
            if (Verbose) Console.Error.WriteLine($"[codecapi] EncodeQP={qp} hr=0x{hr:X8}");
        });
        return ok;
    }

    /// <summary>Try 0…100 quality. False when unsupported.</summary>
    public static bool SetQuality(IMFTransform transform, uint quality0To100)
    {
        var ok = false;
        WithCodec(transform, codec =>
        {
            var api = CommonQuality;
            object value = Math.Clamp(quality0To100, 0u, 100u);
            int hr;
            try { hr = codec.SetValue(ref api, ref value); }
            catch (Exception ex) { hr = ex.HResult; }
            ok = hr >= 0;
            if (Verbose) Console.Error.WriteLine($"[codecapi] Quality={value} hr=0x{hr:X8}");
        });
        return ok;
    }

    private static void WithCodec(IMFTransform transform, Action<ICodecAPI> action)
    {
        var iid = typeof(ICodecAPI).GUID;
        var qi = Marshal.QueryInterface(transform.NativePointer, ref iid, out var codecPtr);
        if (qi != 0 || codecPtr == IntPtr.Zero)
        {
            if (Reported.Add("qi"))
                Console.Error.WriteLine($"[codecapi] QueryInterface(ICodecAPI) on the MFT failed 0x{qi:X8} — settings not applied");
            return;
        }
        object? codec = null;
        try
        {
            codec = Marshal.GetObjectForIUnknown(codecPtr);
            action((ICodecAPI)codec);
        }
        finally
        {
            // The wrapper holds its own reference: left to the finalizer it keeps a discarded encoder alive
            if (codec is not null) Marshal.ReleaseComObject(codec);
            Marshal.Release(codecPtr);
        }
    }

    private static readonly HashSet<string> Reported = new();
    private static readonly bool Verbose =
        string.Equals(Environment.GetEnvironmentVariable("AFTERSCREEN_MF_VERBOSE"), "1", StringComparison.Ordinal);

    private static void Set(ICodecAPI codec, string name, Guid api, object value)
    {
        int hr;
        try { hr = codec.SetValue(ref api, ref value); }
        catch (Exception ex) { hr = ex.HResult; }
        // Report each distinct failure once (ForceKeyFrame is called repeatedly).
        if (hr < 0 && Reported.Add($"{name}:{hr:X8}"))
            Console.Error.WriteLine($"[codecapi] {name} = {value} ({value.GetType().Name}) failed 0x{hr:X8}");
        if (Verbose && Reported.Add($"{name}:probe"))
        {
            var sup = codec.IsSupported(ref api);
            var mod = codec.IsModifiable(ref api);
            object? back = null;
            var g = codec.GetValue(ref api, out back);
            Console.Error.WriteLine(
                $"[codecapi] {name}: set={value} hr=0x{hr:X8} supported=0x{sup:X8} modifiable=0x{mod:X8} " +
                $"get=0x{g:X8} value={back ?? "n/a"}");
        }
    }
}
