#!/usr/bin/env python3
"""Compare an ffmpeg-decoded P010 frame with the source picture, converting the way the receiver does
(10 bit, BT.709, video range). Usage: tone_compare.py decoded.p010 source.bgra W H [frame_index]"""
import struct, sys

path, srcpath, W, H = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
idx = int(sys.argv[5]) if len(sys.argv) > 5 else -1
fs = W * H * 3  # bytes per P010 frame (2 bytes * 1.5)
data = open(path, "rb").read()
n = len(data) // fs
idx = n - 1 if idx < 0 else idx
f = data[idx * fs:(idx + 1) * fs]
src = open(srcpath, "rb").read()

def y_at(x, y): return struct.unpack_from("<H", f, (y * W + x) * 2)[0] >> 6
def uv_at(x, y):
    o = W * H * 2 + ((y // 2) * (W // 2) + x // 2) * 4
    cb, cr = struct.unpack_from("<HH", f, o)
    return cb >> 6, cr >> 6
def src_at(x, y):
    o = (y * W + x) * 4
    return src[o + 2], src[o + 1], src[o]

def receiver_rgb(Y, cb, cr):
    yn = (Y - 64) / 876.0
    u, v = (cb - 512) / 896.0, (cr - 512) / 896.0
    r = yn + 1.5748 * v; g = yn - 0.1873 * u - 0.4681 * v; b = yn + 1.8556 * u
    return [round(min(1, max(0, c)) * 255) for c in (r, g, b)]

print(f"{n} frames decoded, comparing frame {idx}")
greys = [200, 225, 235, 240, 242, 245, 248, 250, 252, 255]
print("grey bands (source -> receiver):")
for i, g in enumerate(greys):
    x = i * W // len(greys) + W // len(greys) // 2
    y = H // 4
    Y = y_at(x, y); cb, cr = uv_at(x, y)
    print(f"  {g:3} -> {receiver_rgb(Y, cb, cr)}   (Y {Y} Cb {cb} Cr {cr}, expected Y {round(64 + 876 * g / 255)})")
print("sky gradient (source vs receiver) and worst error:")
worst = 0
for x in range(0, W, W // 12):
    y = H * 3 // 4
    Y = y_at(x, y); cb, cr = uv_at(x, y)
    rgb = receiver_rgb(Y, cb, cr); s = src_at(x, y)
    e = max(abs(a - b) for a, b in zip(rgb, s)); worst = max(worst, e)
    print(f"  x={x:4}: src {list(s)} recv {rgb} err {e}")
print("worst sky error:", worst)
