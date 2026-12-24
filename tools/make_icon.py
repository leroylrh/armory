# -*- coding: utf-8 -*-
"""生成「藏器 · Armory」应用图标。

产物：
  assets/icon.png       256×256 预览图
  assets/icon.ico       多尺寸图标（256/128/64/48/32/24/16，PNG 压缩条目）
  assets/icon_256.rgba  256×256 原始 RGBA（egui 窗口图标 / 内嵌资源）

设计：石墨黑圆角底 + 7 枚象牙白圆角模块拼成字母 A（Armory / 软件模块化），
正中心一枚琥珀金模块作为视觉焦点（藏器于身 · 可更新/活跃）。
依赖 Pillow（仅开发期生成资源用，运行时不依赖）。
"""
import os
from PIL import Image, ImageDraw, ImageFilter

BASE = os.path.dirname(os.path.abspath(__file__))
ASSETS = os.path.join(os.path.dirname(BASE), "assets")

IVORY_TOP = (249, 249, 243)
IVORY_BOT = (224, 224, 214)
AMBER_TOP = (252, 197, 86)
AMBER_BOT = (230, 157, 32)
AMBER_GLOW = (246, 178, 58)


def lerp(a, b, t):
    return tuple(int(round(a[i] + (b[i] - a[i]) * t)) for i in range(len(a)))


def vgrad(size, c1, c2):
    w, h = size
    strip = Image.new("RGB", (1, h))
    d = ImageDraw.Draw(strip)
    for y in range(h):
        d.point((0, y), fill=lerp(c1, c2, y / max(1, h - 1)))
    return strip.resize((w, h))


def radial(size, center, radius, color, max_alpha, gamma=1.6):
    """径向渐变光晕（先小图分层绘制再模糊放大，边缘柔和）。"""
    w, h = (size, size) if isinstance(size, int) else size
    px = Image.new("L", (max(1, w // 4), max(1, h // 4)), 0)
    d = ImageDraw.Draw(px)
    cx, cy = int(center[0] // 4), int(center[1] // 4)
    r = max(1, int(radius // 4))
    steps = 48
    for i in range(steps):
        t = i / steps
        rr = max(1, int(r * (1 - t)))
        d.ellipse((cx - rr, cy - rr, cx + rr, cy + rr), fill=int(max_alpha * (t ** gamma)))
    px = px.filter(ImageFilter.GaussianBlur(max(1, r / 5))).resize((w, h), Image.LANCZOS)
    solid = Image.new("RGBA", (w, h), color)
    solid.putalpha(px)
    return solid


def rrect_mask(w, h, r, ss=4):
    m = Image.new("L", (w * ss, h * ss), 0)
    ImageDraw.Draw(m).rounded_rectangle((0, 0, w * ss - 1, h * ss - 1), radius=int(r * ss), fill=255)
    return m.resize((w, h), Image.LANCZOS)


def make_bg(size):
    """石墨黑圆角底：斜向渐变 + 左上柔光 + 中心琥珀光晕 + 暗角 + 顶部内描边。"""
    pad = round(size * 44 / 1024)
    radius = round(size * 224 / 1024)
    mask = Image.new("L", (size * 4, size * 4), 0)
    ImageDraw.Draw(mask).rounded_rectangle(
        (pad * 4, pad * 4, (size - pad) * 4, (size - pad) * 4), radius=radius * 4, fill=255
    )
    mask = mask.resize((size, size), Image.LANCZOS)

    low = Image.new("RGB", (128, 128))
    lp = low.load()
    c1, c2 = (46, 46, 42), (15, 15, 14)
    for y in range(128):
        for x in range(128):
            t = (x + y) / 254.0
            t = t * t * (3 - 2 * t) * 0.65 + t * 0.35
            lp[x, y] = lerp(c1, c2, t)
    img = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    img.paste(low.resize((size, size), Image.BICUBIC).convert("RGBA"), (0, 0), mask)

    k = size / 1024.0
    # 暗角
    vig = Image.new("L", (max(1, size // 4), max(1, size // 4)), 0)
    ImageDraw.Draw(vig).ellipse((0, 0, max(1, size // 4), max(1, size // 4)), fill=255)
    vig = vig.filter(ImageFilter.GaussianBlur(max(1, size // 32))).resize((size, size), Image.LANCZOS)
    dark = Image.new("RGBA", (size, size), (0, 0, 0, 90))
    dark.putalpha(vig.point(lambda v: int((255 - v) * 0.42)))
    img = Image.alpha_composite(img, Image.composite(dark, Image.new("RGBA", (size, size), (0, 0, 0, 0)), mask))
    # 左上柔光
    hl = radial(size, (size * 0.24, size * 0.10), size * 0.72, (255, 255, 250), 40, 2.0)
    img = Image.alpha_composite(img, Image.composite(hl, Image.new("RGBA", (size, size), (0, 0, 0, 0)), mask))
    # 中心琥珀光晕（呼应中心模块）
    gl = radial(size, (size * 0.5, size * 0.5), size * 0.30, AMBER_GLOW, 46, 2.2)
    img = Image.alpha_composite(img, Image.composite(gl, Image.new("RGBA", (size, size), (0, 0, 0, 0)), mask))
    # 右下极淡暖色反光
    wr = radial(size, (size * 0.62, size * 0.92), size * 0.45, AMBER_GLOW, 16, 2.0)
    img = Image.alpha_composite(img, Image.composite(wr, Image.new("RGBA", (size, size), (0, 0, 0, 0)), mask))
    # 顶部内描边高光
    rim = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    rd = ImageDraw.Draw(rim)
    inset = round(55 * k)
    rd.rounded_rectangle(
        (inset, inset, size - inset, size - inset),
        radius=round(214 * k),
        outline=(255, 255, 255, 30),
        width=max(1, round(3 * k)),
    )
    fade = Image.new("L", (size, size), 0)
    ImageDraw.Draw(fade).rectangle((0, 0, size, int(size * 0.58)), fill=255)
    fade = fade.filter(ImageFilter.GaussianBlur(max(1, int(110 * k))))
    r2 = rim.copy()
    r2.putalpha(
        Image.composite(
            rim.getchannel("A").point(lambda v: min(255, int(v * 3.2))),
            Image.new("L", (size, size), 0),
            fade,
        )
    )
    img = Image.alpha_composite(img, Image.composite(r2, Image.new("RGBA", (size, size), (0, 0, 0, 0)), mask))
    return img


def tile(img, box, r, top, bot, shadow_alpha=165, glow=None):
    """圆角模块：投影 + 纵向渐变 + 顶部光泽 + 内描边。"""
    x0, y0, x1, y1 = box
    w, h = x1 - x0, y1 - y0
    pad = int(h * 0.5)
    sh = Image.new("RGBA", (w + pad * 2, h + pad * 2), (0, 0, 0, 0))
    ImageDraw.Draw(sh).rounded_rectangle(
        (pad, pad + int(h * 0.075), pad + w, pad + h + int(h * 0.075)), radius=r, fill=(0, 0, 0, shadow_alpha)
    )
    sh = sh.filter(ImageFilter.GaussianBlur(int(h * 0.095)))
    img.alpha_composite(sh, (x0 - pad, y0 - pad))
    if glow:
        g = radial((w * 3, h * 3), (w * 1.5, h * 1.5), int(h * 1.35), glow[0], glow[1], 2.0)
        img.alpha_composite(g, (x0 - w, y0 - h))
    m = rrect_mask(w, h, r)
    layer = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    layer.paste(vgrad((w, h), top, bot).convert("RGB"), (0, 0))
    layer.putalpha(m)
    # 顶部光泽
    gl = Image.new("RGBA", (w, h), (255, 255, 255, 0))
    a = vgrad((w, h), (255, 255, 255), (0, 0, 0)).convert("L").point(lambda v: int((v / 255) ** 1.3 * 52))
    gl.putalpha(a)
    layer = Image.alpha_composite(layer, Image.composite(gl, Image.new("RGBA", (w, h), (0, 0, 0, 0)), m))
    # 内描边
    ol = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    ImageDraw.Draw(ol).rounded_rectangle(
        (1, 1, w - 2, h - 2), radius=r - 1, outline=(255, 255, 255, 64), width=max(2, int(w * 0.013))
    )
    ol.putalpha(Image.composite(ol.getchannel("A"), Image.new("L", (w, h), 0), m))
    layer = Image.alpha_composite(layer, ol)
    img.alpha_composite(layer, (x0, y0))


def render(size=2048):
    """按 2048 基准绘制，再降采样输出，保证小尺寸边缘平滑。"""
    k = size / 1024.0
    img = make_bg(size)
    # 7 枚模块拼成字母 A：顶部 1 枚、中排 3 枚、底排左右各 1 枚；正中为琥珀金
    cell = round(214 * k)
    gap = round(30 * k)
    total = 3 * cell + 2 * gap
    x0 = (size - total) // 2
    y0 = (size - total) // 2
    r = round(64 * k)
    cells = [(1, 0), (0, 1), (1, 1), (2, 1), (0, 2), (2, 2)]
    for cx, cy in cells:
        x = x0 + cx * (cell + gap)
        y = y0 + cy * (cell + gap)
        if (cx, cy) == (1, 1):
            tile(img, (x, y, x + cell, y + cell), r, AMBER_TOP, AMBER_BOT, 170, (AMBER_GLOW, 34))
        else:
            tile(img, (x, y, x + cell, y + cell), r, IVORY_TOP, IVORY_BOT)
    return img


def main():
    os.makedirs(ASSETS, exist_ok=True)
    master = render(2048)
    icon256 = master.resize((256, 256), Image.LANCZOS)
    icon256.save(os.path.join(ASSETS, "icon.png"))
    with open(os.path.join(ASSETS, "icon_256.rgba"), "wb") as f:
        f.write(icon256.tobytes())
    sizes = [(256, 256), (128, 128), (64, 64), (48, 48), (32, 32), (24, 24), (16, 16)]
    master.resize((512, 512), Image.LANCZOS).save(os.path.join(ASSETS, "icon.ico"), format="ICO", sizes=sizes)
    print("icon generated:", [s[0] for s in sizes])


if __name__ == "__main__":
    main()
