# -*- coding: utf-8 -*-
"""生成 Inno Setup 安装向导的品牌图（WizardImageFile / WizardSmallImageFile）。

产物（assets/wizard/）：
  wizard_image_{100,125,150,175,200}.png   左侧大图（164:314 比例；按 Inno 6.6+ 各 DPI 图像区尺寸 1:1 出图）
  wizard_small_{100,125,150,175,200}.png   右上角小图（方形、透明底；按 Inno 6.6+ 各 DPI 图像区尺寸 1:1 出图）

设计沿用应用图标（assets/icon.ico）：石墨黑底 + 象牙白模块 A + 琥珀中心；
大图下方补「藏器 / ARMORY」字标与定位语，替换 Inno 默认的「纸箱+光盘」占位图。
依赖 Pillow（仅开发期生成资源用），图标母版直接复用 make_icon.render()。
"""
import os
import sys

from PIL import Image, ImageDraw, ImageFilter, ImageFont

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import make_icon  # noqa: E402

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "assets", "wizard")

FONT_BD = r"C:\Windows\Fonts\msyhbd.ttc"
FONT_RG = r"C:\Windows\Fonts\msyh.ttc"

IVORY = (245, 245, 240)
MUTED = (176, 176, 168)
DIM = (124, 124, 118)
AMBER = (245, 177, 59)

# Inno Setup 6.6+ 默认字体/WizardSizePercent 下各 DPI 的图像区尺寸（见 ISetup.chm → WizardImageFile / WizardSmallImageFile）
LARGE_SIZES = [(202, 386), (269, 515), (336, 643), (403, 772), (430, 824)]
SMALL_SIZES = [58, 77, 97, 116, 124]
SCALES = ["100", "125", "150", "175", "200"]

SS = 3  # 大图超采样倍数（先按 3 倍绘制再 LANCZOS 缩回，边缘更干净）


def font(path, size):
    return ImageFont.truetype(path, max(1, int(round(size))))


def draw_tracked_center(draw, cx, cy, text, fnt, fill, tracking):
    """把带字距的文本整体居中绘制在 (cx, cy)。"""
    widths = [draw.textlength(ch, font=fnt) for ch in text]
    total = sum(widths) + tracking * (len(text) - 1)
    x = cx - total / 2.0
    for ch, cw in zip(text, widths):
        draw.text((x, cy), ch, font=fnt, fill=fill, anchor="lm")
        x += cw + tracking


def render_large(W, H, master):
    w, h = W * SS, H * SS

    # ---- 石墨黑斜向渐变底（与图标底板同色系） ----
    low = Image.new("RGB", (128, 128))
    lp = low.load()
    c1, c2 = (48, 48, 44), (13, 13, 12)
    for y in range(128):
        for x in range(128):
            t = (x * 0.45 + y * 0.85) / (127 * 1.30)
            t = min(1.0, max(0.0, t))
            t = t * t * (3 - 2 * t) * 0.60 + t * 0.40
            lp[x, y] = make_icon.lerp(c1, c2, t)
    img = low.resize((w, h), Image.BICUBIC).convert("RGBA")

    # 图标背后的琥珀光晕 + 顶部柔光（呼应图标里的中心琥珀模块）
    img = Image.alpha_composite(img, make_icon.radial((w, h), (w * 0.50, h * 0.265), w * 0.66, make_icon.AMBER_GLOW, 66, 2.1))
    img = Image.alpha_composite(img, make_icon.radial((w, h), (w * 0.26, h * 0.02), w * 0.95, (255, 255, 250), 30, 2.0))
    # 底部极淡暖色反光
    img = Image.alpha_composite(img, make_icon.radial((w, h), (w * 0.70, h * 0.98), w * 0.60, make_icon.AMBER_GLOW, 20, 2.0))
    # 四边轻微暗角
    vig = Image.new("L", (max(1, w // 6), max(1, h // 6)), 0)
    vd = ImageDraw.Draw(vig)
    vd.rectangle((0, 0, vig.width - 1, vig.height - 1), fill=255)
    vd.rectangle((vig.width // 9, vig.height // 14, vig.width - vig.width // 9, vig.height - vig.height // 14), fill=0)
    vig = vig.filter(ImageFilter.GaussianBlur(max(1, vig.width // 7))).resize((w, h), Image.BICUBIC)
    dark = Image.new("RGBA", (w, h), (0, 0, 0, 110))
    dark.putalpha(vig)
    img = Image.alpha_composite(img, dark)

    # ---- 应用图标（圆角方块 A 标记） ----
    icon_side = int(round(w * 0.56))
    icon = master.resize((icon_side, icon_side), Image.LANCZOS)
    ix = (w - icon_side) // 2
    iy = int(round(h * 0.082))
    # 图标投影
    shadow = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    sd = ImageDraw.Draw(shadow)
    pad = int(icon_side * 0.04)
    sd.rounded_rectangle(
        (ix + pad, iy + int(icon_side * 0.06), ix + icon_side - pad, iy + icon_side + int(icon_side * 0.06)),
        radius=int(icon_side * 0.22),
        fill=(0, 0, 0, 150),
    )
    shadow = shadow.filter(ImageFilter.GaussianBlur(max(1, int(icon_side * 0.07))))
    img = Image.alpha_composite(img, shadow)
    img.alpha_composite(icon, (ix, iy))

    draw = ImageDraw.Draw(img)

    # ---- 中文名「藏器」 ----
    name_size = w * 0.205
    f_name = font(FONT_BD, name_size)
    draw.text((w / 2.0, h * 0.500), "藏器", font=f_name, fill=IVORY, anchor="mm")

    # ---- 英文名 ARMORY（琥珀色、加宽字距） ----
    f_en = font(FONT_BD, w * 0.060)
    draw_tracked_center(draw, w / 2.0, h * 0.592, "ARMORY", f_en, AMBER, tracking=w * 0.018)

    # ---- 细分隔线 ----
    ly = int(round(h * 0.652))
    lw = int(round(w * 0.14))
    draw.line((w / 2.0 - lw, ly, w / 2.0 + lw, ly), fill=(255, 255, 255, 46), width=max(1, int(round(SS * 0.9))))

    # ---- 定位语 ----
    f_tag = font(FONT_RG, w * 0.070)
    draw.text((w / 2.0, h * 0.712), "本地软件环境清单", font=f_tag, fill=MUTED, anchor="mm")
    draw.text((w / 2.0, h * 0.768), "一键安装 · 一键更新", font=f_tag, fill=MUTED, anchor="mm")

    # ---- 底部小字（品牌释义） ----
    f_motto = font(FONT_RG, w * 0.052)
    draw_tracked_center(draw, w / 2.0, h * 0.916, "藏器于身 · 待时而动", f_motto, DIM, tracking=w * 0.006)

    return img.resize((W, H), Image.LANCZOS)


def render_small(S, master):
    ss = 4
    size = S * ss
    canvas = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    side = int(round(size * 0.94))
    icon = master.resize((side, side), Image.LANCZOS)
    off = (size - side) // 2
    canvas.alpha_composite(icon, (off, off))
    return canvas.resize((S, S), Image.LANCZOS)


def main():
    os.makedirs(OUT, exist_ok=True)
    master = make_icon.render(2048)

    for scale, (W, H) in zip(SCALES, LARGE_SIZES):
        im = render_large(W, H, master)
        p = os.path.join(OUT, "wizard_image_%s.png" % scale)
        im.save(p)
        print("large %s: %s %dx%d" % (scale, os.path.basename(p), W, H))

    for scale, S in zip(SCALES, SMALL_SIZES):
        im = render_small(S, master)
        p = os.path.join(OUT, "wizard_small_%s.png" % scale)
        im.save(p)
        print("small %s: %s %dx%d" % (scale, os.path.basename(p), S, S))

    # 预览拼图（仅供自检，放在临时目录，不进仓库）
    preview = Image.new("RGB", (202 + 20 + 58 + 20 + 269, 515), (245, 245, 244))
    preview.paste(Image.open(os.path.join(OUT, "wizard_image_100.png")).convert("RGB"), (0, 0))
    s100 = Image.open(os.path.join(OUT, "wizard_small_100.png")).convert("RGBA")
    preview.paste(s100, (202 + 20, 20), s100)
    preview.paste(Image.open(os.path.join(OUT, "wizard_image_125.png")).convert("RGB"), (202 + 20 + 58 + 20, 0))
    prev_path = os.path.join(os.environ.get("TEMP", "."), "wizard_preview.png")
    preview.save(prev_path)
    print("preview:", prev_path)


if __name__ == "__main__":
    main()