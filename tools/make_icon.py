# -*- coding: utf-8 -*-
"""生成应用图标：assets/icon.png、assets/icon.ico、assets/icon_256.rgba（纯标准库实现）"""
import os, struct, zlib, math

BASE = os.path.dirname(os.path.abspath(__file__))
ASSETS = os.path.join(os.path.dirname(BASE), "assets")

C1 = (46, 211, 173)   # 清新薄荷绿
C2 = (79, 168, 248)   # 天空蓝
BOLT = [(150, 28), (78, 138), (124, 138), (102, 228), (184, 112), (136, 112), (166, 28)]


def rounded_rect_cov(x, y, n):
    """返回 (x,y) 处圆角方形覆盖度（超采样）"""
    r = n * 0.235
    pad = n * 0.04
    x0, y0, x1, y1 = pad, pad, n - pad, n - pad
    cx = min(max(x, x0 + r), x1 - r)
    cy = min(max(y, y0 + r), y1 - r)
    d = math.hypot(x - cx, y - cy) - r
    return 1.0 if d <= 0 else 0.0


def point_in_poly(px, py, poly):
    inside = False
    j = len(poly) - 1
    for i in range(len(poly)):
        xi, yi = poly[i]
        xj, yj = poly[j]
        if ((yi > py) != (yj > py)) and (px < (xj - xi) * (py - yi) / (yj - yi + 1e-12) + xi):
            inside = not inside
        j = i
    return inside


def render(n):
    ss = 3
    px = bytearray(n * n * 4)
    for y in range(n):
        for x in range(n):
            ar = ag = ab = aa = 0.0
            for sy in range(ss):
                for sx in range(ss):
                    fx = x + (sx + 0.5) / ss
                    fy = y + (sy + 0.5) / ss
                    cov = rounded_rect_cov(fx, fy, n)
                    if cov <= 0:
                        continue
                    t = (fx / n * 0.55 + fy / n * 0.45)
                    r = C1[0] + (C2[0] - C1[0]) * t
                    g = C1[1] + (C2[1] - C1[1]) * t
                    b = C1[2] + (C2[2] - C1[2]) * t
                    # 左上角柔光高光
                    hl = max(0.0, 1.0 - math.hypot(fx - n * 0.22, fy - n * 0.16) / (n * 0.55)) * 0.22
                    if hl > 0:
                        r += (255 - r) * hl
                        g += (255 - g) * hl
                        b += (255 - b) * hl
                    # 闪电
                    if point_in_poly(fx, fy, BOLT):
                        r, g, b = 255, 255, 255
                    ar += r
                    ag += g
                    ab += b
                    aa += 1
            k = aa / (ss * ss)
            i = (y * n + x) * 4
            if aa > 0:
                px[i] = int(ar / aa + 0.5)
                px[i + 1] = int(ag / aa + 0.5)
                px[i + 2] = int(ab / aa + 0.5)
            px[i + 3] = int(k * 255 + 0.5)
    return bytes(px)


def png_bytes(n, rgba):
    raw = bytearray()
    for y in range(n):
        raw.append(0)
        raw += rgba[y * n * 4:(y + 1) * n * 4]

    def chunk(tag, data):
        c = struct.pack(">I", len(data)) + tag + data
        return c + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    ihdr = struct.pack(">IIBBBBB", n, n, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + chunk(b"IEND", b"")


def main():
    os.makedirs(ASSETS, exist_ok=True)
    sizes = [256, 64, 48, 32, 16]
    blobs = []
    for n in sizes:
        rgba = render(n)
        blobs.append((n, rgba, png_bytes(n, rgba)))
    big = next(b for n, r, b in blobs if n == 256)
    with open(os.path.join(ASSETS, "icon.png"), "wb") as f:
        f.write(big)
    with open(os.path.join(ASSETS, "icon_256.rgba"), "wb") as f:
        f.write(next(r for n, r, b in blobs if n == 256))
    # ICO：每个尺寸一条 PNG 压缩条目
    header = struct.pack("<HHH", 0, 1, len(blobs))
    entries = b""
    offset = 6 + 16 * len(blobs)
    data = b""
    for n, _, png in blobs:
        w = 0 if n >= 256 else n
        entries += struct.pack("<BBBBHHII", w, w, 0, 0, 1, 32, len(png), offset)
        data += png
        offset += len(png)
    with open(os.path.join(ASSETS, "icon.ico"), "wb") as f:
        f.write(header + entries + data)
    print("icon generated:", sizes)


if __name__ == "__main__":
    main()