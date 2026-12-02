//! BC7 (mode 6 only) block encoding as a compute shader. It is a line-for-line port of the CPU encoder
//! in `afterscreen-tiles` (min/max luma endpoints, integer projection, index flip, p-bits), so the output is
//! bit-identical; a test compares the two on many pictures.

/// BC7 mode-6 interpolation weights; `t` in 0..=64 maps to the nearest, first on ties.
const WEIGHTS: [i32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

fn lut() -> Vec<u32> {
    (0..=64).map(|t| {
        let mut best = 0;
        let mut best_err = i32::MAX;
        for (k, w) in WEIGHTS.iter().enumerate() {
            let e = (w - t).abs();
            if e < best_err { best_err = e; best = k as u32; }
        }
        best
    }).collect()
}

/// The shader source. Bindings: 0 picture (BGRx words), 1 run table, 2 output words, 3 parameters.
pub fn wgsl() -> String {
    let lut_items: Vec<String> = lut().iter().map(|v| format!("{v}u")).collect();
    format!(r#"
struct Params {{ width: u32, height: u32, stride_w: u32, nruns: u32, total: u32 }}
@group(0) @binding(0) var<storage, read> cur: array<u32>;
// Per run, 6 words: first block (prefix), blocks wide, first block x, first block y, output word offset, unused.
@group(0) @binding(1) var<storage, read> runs: array<u32>;
@group(0) @binding(2) var<storage, read_write> out: array<u32>;
@group(0) @binding(3) var<storage, read> p: Params;

const LUT = array<u32, 65>({lut});

fn find_run(b: u32) -> u32 {{
    var lo = 0u;
    var hi = p.nruns;
    while (hi - lo > 1u) {{
        let mid = (lo + hi) / 2u;
        if (runs[mid * 6u] <= b) {{ lo = mid; }} else {{ hi = mid; }}
    }}
    return lo;
}}

fn put(w: ptr<function, array<u32, 4>>, pos: u32, v: u32, n: u32) {{
    let wi = pos >> 5u;
    let sh = pos & 31u;
    (*w)[wi] = (*w)[wi] | (v << sh);
    if (sh + n > 32u) {{ (*w)[wi + 1u] = (*w)[wi + 1u] | (v >> (32u - sh)); }}
}}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {{
    let b = gid.x;
    if (b >= p.total) {{ return; }}
    let r = find_run(b);
    let base = r * 6u;
    let k = b - runs[base];
    let bw = runs[base + 1u];
    let bx = runs[base + 2u] + k % bw;
    let by = runs[base + 3u] + k / bw;

    // The 16 pixels of the block (edge blocks repeat the last row and column), as r, g, b, a.
    var px: array<vec4<i32>, 16>;
    for (var y = 0u; y < 4u; y = y + 1u) {{
        let py = min(by * 4u + y, p.height - 1u);
        for (var x = 0u; x < 4u; x = x + 1u) {{
            let qx = min(bx * 4u + x, p.width - 1u);
            let w = cur[py * p.stride_w + qx];
            px[y * 4u + x] = vec4<i32>(i32((w >> 16u) & 255u), i32((w >> 8u) & 255u), i32(w & 255u), i32(w >> 24u));
        }}
    }}

    // Endpoints: the first darkest and the first brightest pixel (luma 2r + 5g + b).
    var min_l = 2147483647;
    var max_l = -2147483647;
    var e0 = px[0];
    var e1 = px[0];
    for (var i = 0u; i < 16u; i = i + 1u) {{
        let l = 2 * px[i].x + 5 * px[i].y + px[i].z;
        if (l < min_l) {{ min_l = l; e0 = px[i]; }}
        if (l > max_l) {{ max_l = l; e1 = px[i]; }}
    }}

    var idx: array<u32, 16>;
    for (var i = 0u; i < 16u; i = i + 1u) {{ idx[i] = 0u; }}
    if (min_l != max_l) {{
        let d = e1.xyz - e0.xyz;
        let denom = d.x * d.x + d.y * d.y + d.z * d.z;
        if (denom != 0) {{
            for (var i = 0u; i < 16u; i = i + 1u) {{
                let q = px[i].xyz - e0.xyz;
                let dot = q.x * d.x + q.y * d.y + q.z * d.z;
                var t = 0;
                if (dot > 0) {{ t = min((dot * 64) / denom, 64); }}
                idx[i] = LUT[u32(t)];
            }}
        }}
    }}
    if (idx[0] >= 8u) {{
        let tmp = e0;
        e0 = e1;
        e1 = tmp;
        for (var i = 0u; i < 16u; i = i + 1u) {{ idx[i] = 15u - idx[i]; }}
    }}

    // Mode 6: 7-bit mode field, endpoints (7 bits per channel, r/g/b/a interleaved e0, e1), two p-bits,
    // then 16 indices of 4 bits (3 for the first).
    var wd: array<u32, 4>;
    wd[0] = 0u; wd[1] = 0u; wd[2] = 0u; wd[3] = 0u;
    var pos = 0u;
    put(&wd, pos, 64u, 7u); pos = pos + 7u;
    let a0 = e0; let a1 = e1;
    put(&wd, pos, u32(a0.x >> 1) & 127u, 7u); pos = pos + 7u;
    put(&wd, pos, u32(a1.x >> 1) & 127u, 7u); pos = pos + 7u;
    put(&wd, pos, u32(a0.y >> 1) & 127u, 7u); pos = pos + 7u;
    put(&wd, pos, u32(a1.y >> 1) & 127u, 7u); pos = pos + 7u;
    put(&wd, pos, u32(a0.z >> 1) & 127u, 7u); pos = pos + 7u;
    put(&wd, pos, u32(a1.z >> 1) & 127u, 7u); pos = pos + 7u;
    put(&wd, pos, u32(a0.w >> 1) & 127u, 7u); pos = pos + 7u;
    put(&wd, pos, u32(a1.w >> 1) & 127u, 7u); pos = pos + 7u;
    put(&wd, pos, u32(a0.x & 1), 1u); pos = pos + 1u;
    put(&wd, pos, u32(a1.x & 1), 1u); pos = pos + 1u;
    for (var i = 0u; i < 16u; i = i + 1u) {{
        var n = 4u;
        if (i == 0u) {{ n = 3u; }}
        put(&wd, pos, idx[i], n);
        pos = pos + n;
    }}
    let o = runs[base + 4u] + k * 4u;
    out[o] = wd[0]; out[o + 1u] = wd[1]; out[o + 2u] = wd[2]; out[o + 3u] = wd[3];
}}
"#, lut = lut_items.join(", "))
}
