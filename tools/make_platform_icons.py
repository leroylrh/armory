#!/usr/bin/env python3
"""把 Komi Store 的平台图标（Android Vector Drawable pathData）栅格化为 32×32 白色 RGBA 蒙版，
写入 assets/plat_{android,windows,macos,linux}.rgba，供侧栏「平台」筛选逐像素 tint 使用。

图标 pathData 来自 komi-store/komi-store（Apache-2.0）：
core/presentation/src/commonMain/composeResources/drawable/ic_platform_*.xml
用法：python tools/make_platform_icons.py
"""
import math
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

SIZE = 32
SS = 8  # 每个像素 SS×SS 超采样

from platform_icon_paths import ICONS  # noqa: E402


def tokens(d):
    """路径字符串 → [(cmd, [numbers...])]，支持隐式重复命令与负数/小数点连写。"""
    out = []
    i = 0
    cmd = None
    n = len(d)
    while i < n:
        ch = d[i]
        if ch.isalpha():
            cmd = ch
            out.append([cmd, []])
            i += 1
            continue
        if ch in " ,\t\r\n":
            i += 1
            continue
        m = re.match(r"[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?", d[i:])
        if not m:
            i += 1
            continue
        out[-1][1].append(float(m.group(0)))
        i += len(m.group(0))
    return out


def arc_points(x1, y1, rx, ry, phi, large, sweep, x2, y2, steps=16):
    """SVG 端点式椭圆弧 → 折线点（不含起点）。"""
    if rx == 0 or ry == 0:
        return [(x2, y2)]
    phi = math.radians(phi)
    cp, sp = math.cos(phi), math.sin(phi)
    dx, dy = (x1 - x2) / 2.0, (y1 - y2) / 2.0
    x1p, y1p = cp * dx + sp * dy, -sp * dx + cp * dy
    rx, ry = abs(rx), abs(ry)
    lam = x1p * x1p / (rx * rx) + y1p * y1p / (ry * ry)
    if lam > 1:
        rx *= math.sqrt(lam)
        ry *= math.sqrt(lam)
    num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p
    den = rx * rx * y1p * y1p + ry * ry * x1p * x1p
    coef = math.sqrt(max(0.0, num / den)) if den else 0.0
    if large == sweep:
        coef = -coef
    cxp, cyp = coef * rx * y1p / ry, -coef * ry * x1p / rx
    cx = cp * cxp - sp * cyp + (x1 + x2) / 2.0
    cy = sp * cxp + cp * cyp + (y1 + y2) / 2.0
    ang = lambda ux, uy, vx, vy: math.atan2(ux * vy - uy * vx, ux * vx + uy * vy)
    t1 = ang(1, 0, (x1p - cxp) / rx, (y1p - cyp) / ry)
    dt = ang((x1p - cxp) / rx, (y1p - cyp) / ry, (-x1p - cxp) / rx, (-y1p - cyp) / ry)
    if sweep == 0 and dt > 0:
        dt -= 2 * math.pi
    elif sweep == 1 and dt < 0:
        dt += 2 * math.pi
    pts = []
    for k in range(1, steps + 1):
        t = t1 + dt * k / steps
        x, y = rx * math.cos(t), ry * math.sin(t)
        pts.append((cp * x - sp * y + cx, sp * x + cp * y + cy))
    return pts


def flatten(d):
    """路径 → (子路径列表, 填充规则)。子路径为闭合折线点列。"""
    subs = []
    cur = []
    x = y = sx = sy = 0.0
    prev_cmd = ""
    prev_ctrl = (0.0, 0.0)
    for cmd, a in tokens(d):
        rel = cmd.islower()
        c = cmd.upper()
        i = 0
        while True:
            if c == "M":
                if cur:
                    subs.append(cur)
                nx, ny = a[i], a[i + 1]
                i += 2
                if rel:
                    nx, ny = x + nx, y + ny
                x, y = nx, ny
                sx, sy = x, y
                cur = [(x, y)]
                c = "L"
                rel = cmd.islower()
            elif c == "L":
                nx, ny = a[i], a[i + 1]
                i += 2
                if rel:
                    nx, ny = x + nx, y + ny
                x, y = nx, ny
                cur.append((x, y))
            elif c == "H":
                nx = a[i] + (x if rel else 0)
                i += 1
                x = nx
                cur.append((x, y))
            elif c == "V":
                ny = a[i] + (y if rel else 0)
                i += 1
                y = ny
                cur.append((x, y))
            elif c in ("C", "S"):
                if c == "C":
                    x1, y1, x2, y2, nx, ny = a[i : i + 6]
                    i += 6
                    if rel:
                        x1, y1, x2, y2, nx, ny = x + x1, y + y1, x + x2, y + y2, x + nx, y + ny
                    c1 = (x1, y1)
                else:
                    x2, y2, nx, ny = a[i : i + 4]
                    i += 4
                    if rel:
                        x2, y2, nx, ny = x + x2, y + y2, x + nx, y + ny
                    if prev_cmd in ("C", "c", "S", "s"):
                        c1 = (2 * x - prev_ctrl[0], 2 * y - prev_ctrl[1])
                    else:
                        c1 = (x, y)
                c2 = (x2, y2)
                for k in range(1, 13):
                    t = k / 12.0
                    mt = 1 - t
                    px = mt**3 * x + 3 * mt * mt * t * c1[0] + 3 * mt * t * t * c2[0] + t**3 * nx
                    py = mt**3 * y + 3 * mt * mt * t * c1[1] + 3 * mt * t * t * c2[1] + t**3 * ny
                    cur.append((px, py))
                prev_ctrl = c2
                x, y = nx, ny
            elif c == "A":
                rx, ry, phi, large, sweep, nx, ny = a[i : i + 7]
                i += 7
                if rel:
                    nx, ny = x + nx, y + ny
                cur.extend(arc_points(x, y, rx, ry, phi, int(large), int(sweep), nx, ny))
                x, y = nx, ny
            elif c == "Z":
                if cur:
                    cur.append((sx, sy))
                    subs.append(cur)
                cur = []
                x, y = sx, sy
            else:
                raise ValueError("unsupported cmd " + cmd)
            prev_cmd = cmd
            if i >= len(a):
                break
            if c == "Z":
                break
    if cur:
        subs.append(cur)
    return subs


def rasterize(subs, rule):
    """扫描线超采样 → 32×32 覆盖率数组。"""
    edges = []
    ymin, ymax = 1e9, -1e9
    for poly in subs:
        for (x1, y1), (x2, y2) in zip(poly, poly[1:] + poly[:1]):
            if y1 == y2:
                continue
            d = 1 if y2 > y1 else -1
            if y1 > y2:
                x1, y1, x2, y2 = x2, y2, x1, y1
            edges.append((x1, y1, x2, y2, d))
            ymin = min(ymin, y1)
            ymax = max(ymax, y2)
    cov = [[0] * SIZE for _ in range(SIZE)]
    sy0 = max(0, int(math.floor(ymin * SS)))
    sy1 = min(SIZE * SS - 1, int(math.ceil(ymax * SS)))
    for sy in range(sy0, sy1 + 1):
        py = (sy + 0.5) / SS
        xs = []
        for (x1, y1, x2, y2, d) in edges:
            if y1 <= py < y2:
                t = (py - y1) / (y2 - y1)
                xs.append((x1 + t * (x2 - x1), d))
        if not xs:
            continue
        xs.sort()
        spans = []
        if rule == "evenodd":
            for k in range(0, len(xs) - 1, 2):
                spans.append((xs[k][0], xs[k + 1][0]))
        else:
            wind = 0
            start = None
            for xx, w in xs:
                nw = wind + w
                if wind == 0 and nw != 0:
                    start = xx
                elif wind != 0 and nw == 0 and start is not None:
                    spans.append((start, xx))
                    start = None
                wind = nw
        row = sy // SS
        for a, b in spans:
            lo = max(0, int(math.ceil(a * SS - 0.5)))
            hi = min(SIZE * SS - 1, int(math.floor(b * SS - 0.5)))
            for sx in range(lo, hi + 1):
                cov[row][sx // SS] += 1
    return cov


def make(name, rule, d):
    subs = flatten(d)
    cov = rasterize(subs, rule)
    out = bytearray()
    for row in cov:
        for v in row:
            a = max(0, min(255, round(v * 255 / (SS * SS))))
            out += bytes((255, 255, 255, a))
    dst = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "assets", f"plat_{name}.rgba")
    with open(dst, "wb") as f:
        f.write(out)
    print("wrote", dst, len(out))


if __name__ == "__main__":
    for name, (rule, d) in ICONS.items():
        make(name, rule, d)