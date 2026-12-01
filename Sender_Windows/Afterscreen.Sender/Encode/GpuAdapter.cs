using Vortice.DXGI;

namespace Afterscreen.Sender.Encode;

/// <summary>DXGI adapter snapshot. Vendor-agnostic; Iris is just one preferred VendorId.</summary>
public sealed record GpuAdapterInfo(
    long AdapterLuid,
    string Description,
    uint VendorId,
    uint DeviceId,
    bool IsHardware)
{
    public const uint VendorIntel = 0x8086;
    public const uint VendorNvidia = 0x10DE;
    public const uint VendorAmd = 0x1002;

    public bool IsIntel => VendorId == VendorIntel;
    public bool IsNvidia => VendorId == VendorNvidia;
    public bool IsAmd => VendorId == VendorAmd;
}

public static class GpuAdapters
{
    /// <summary>Hardware adapters first (Intel → NVIDIA → AMD → other), then WARP.</summary>
    public static IReadOnlyList<GpuAdapterInfo> List()
    {
        using var factory = DXGI.CreateDXGIFactory1<IDXGIFactory1>();
        var list = new List<GpuAdapterInfo>();
        for (uint i = 0; factory.EnumAdapters1(i, out var adapter).Success; i++)
        {
            using (adapter)
            {
                var d = adapter.Description1;
                list.Add(new GpuAdapterInfo(
                    ((long)d.Luid.HighPart << 32) | (uint)d.Luid.LowPart,
                    d.Description ?? $"Adapter{i}",
                    d.VendorId,
                    d.DeviceId,
                    (d.Flags & AdapterFlags.Software) == 0));
            }
        }
        return list
            .OrderByDescending(a => a.IsHardware)
            .ThenBy(a => a.IsIntel ? 0 : a.IsNvidia ? 1 : a.IsAmd ? 2 : 3)
            .ToList();
    }

    public static GpuAdapterInfo? Prefer(IEnumerable<GpuAdapterInfo>? adapters = null)
    {
        var list = adapters?.ToList() ?? List().ToList();
        return list.FirstOrDefault(a => a.IsHardware && a.IsIntel)
               ?? list.FirstOrDefault(a => a.IsHardware)
               ?? list.FirstOrDefault();
    }

    /// <summary>
    /// Adapter that owns the selected capture monitor (<c>AFTERSCREEN_OUTPUT</c>). Capture and encode must share
    /// this device for the GPU picture / zero-copy path; <see cref="Prefer"/> alone picks Intel first and breaks
    /// VDD sitting on NVIDIA (or any non-Intel output).
    /// <para>
    /// Override with <c>AFTERSCREEN_GPU_ADAPTER=intel|nvidia|amd</c> (forces vendor) or leave unset for capture match.
    /// </para>
    /// </summary>
    public static GpuAdapterInfo? PreferForCapture(string? outputSpec = null, IEnumerable<GpuAdapterInfo>? adapters = null)
    {
        var list = adapters?.ToList() ?? List().ToList();
        var force = Environment.GetEnvironmentVariable("AFTERSCREEN_GPU_ADAPTER");
        if (!string.IsNullOrWhiteSpace(force))
        {
            var forced = force.Trim().ToLowerInvariant() switch
            {
                "intel" => list.FirstOrDefault(a => a.IsHardware && a.IsIntel),
                "nvidia" => list.FirstOrDefault(a => a.IsHardware && a.IsNvidia),
                "amd" => list.FirstOrDefault(a => a.IsHardware && a.IsAmd),
                _ => null,
            };
            if (forced is not null) return forced;
        }

        try
        {
            var outputs = Capture.DxgiCapture.ListOutputs();
            var sel = Capture.DxgiCapture.SelectOutput(outputs, outputSpec);
            if (sel is not null)
            {
                var match = list.FirstOrDefault(a => a.IsHardware && a.AdapterLuid == sel.AdapterLuid);
                if (match is not null) return match;
            }
        }
        catch
        {
            // DXGI enum can fail in headless CI; fall through.
        }

        return Prefer(list);
    }
}
