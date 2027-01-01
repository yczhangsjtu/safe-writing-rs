#!/usr/bin/env python3
"""Generates Safe Writing launcher icons (legacy + adaptive) and app asset icon."""
import os
import math
import numpy as np
from PIL import Image, ImageDraw, ImageFilter

HERE = os.path.dirname(os.path.abspath(__file__))
MOBILE_DIR = os.path.abspath(os.path.join(HERE, '..'))
RES_DIR = os.path.join(MOBILE_DIR, 'android', 'app', 'src', 'main', 'res')
ASSET_ICON_DIR = os.path.join(MOBILE_DIR, 'assets', 'icon')

SS = 4  # supersampling factor relative to 512 master


def hex_rgb(h):
    h = h.lstrip('#')
    return tuple(int(h[i:i + 2], 16) for i in (0, 2, 4))


def make_gradient_bg(size):
    w = h = size
    yy, xx = np.mgrid[0:h, 0:w].astype(np.float32)
    t = ((xx / max(1, w - 1)) * 0.42 + (yy / max(1, h - 1)) * 0.58)
    c0 = np.array(hex_rgb('#2E1065'), dtype=np.float32)
    c1 = np.array(hex_rgb('#5B21B6'), dtype=np.float32)
    c2 = np.array(hex_rgb('#7C3AED'), dtype=np.float32)
    c3 = np.array(hex_rgb('#8B5CF6'), dtype=np.float32)
    col = np.zeros((h, w, 3), dtype=np.float32)
    m1 = t < 0.45
    tt1 = (t[m1] / 0.45)[:, None]
    col[m1] = c0 * (1 - tt1) + c1 * tt1
    tt2 = ((t[~m1] - 0.45) / 0.55)[:, None]
    col[~m1] = c1 * (1 - tt2) + c2 * tt2
    # soft radial glow upper-left
    dist2 = ((xx / w - 0.28) ** 2 + (yy / h - 0.24) ** 2) / 0.32
    glow = np.clip(1.0 - dist2, 0.0, 1.0)[..., None] * 0.24
    col = col * (1 - glow) + c3 * glow
    arr = np.clip(col, 0, 255).astype(np.uint8)
    alpha = np.full((h, w, 1), 255, dtype=np.uint8)
    return Image.fromarray(np.concatenate([arr, alpha], axis=2), 'RGBA')


def rounded_mask(size, radius):
    m = Image.new('L', (size, size), 0)
    d = ImageDraw.Draw(m)
    d.rounded_rectangle((0, 0, size - 1, size - 1), radius=radius, fill=255)
    return m


def draw_book_emblem(canvas, emblem_w, center_xy):
    """Draws open notebook + golden padlock onto RGBA image at supersampled resolution."""
    S = canvas.width
    W = emblem_w
    H = W * 0.88
    cx, cy = center_xy

    layer = Image.new('RGBA', (S, S), (0, 0, 0, 0))
    d = ImageDraw.Draw(layer)

    def box(x0, y0, x1, y1):
        return (cx + (x0 - 0.5) * W, cy + (y0 - 0.5) * H,
                cx + (x1 - 0.5) * W, cy + (y1 - 0.5) * H)

    def pts(p):
        return [(cx + (x - 0.5) * W, cy + (y - 0.5) * H) for x, y in p]

    # soft shadow under book & lock
    shadow = Image.new('RGBA', (S, S), (0, 0, 0, 0))
    sd = ImageDraw.Draw(shadow)
    sd.ellipse(box(0.03, 0.52, 0.97, 0.90), fill=(20, 8, 45, 95))
    sd.rounded_rectangle(box(0.33, 0.38, 0.79, 0.88), radius=0.05 * W, fill=(20, 8, 45, 95))
    shadow = shadow.filter(ImageFilter.GaussianBlur(W * 0.045))
    layer = Image.alpha_composite(layer, shadow)
    d = ImageDraw.Draw(layer)

    # hardcover spine/bottom board peeking beneath pages
    d.polygon(pts([(0.02, 0.31), (0.5, 0.22), (0.98, 0.31), (0.98, 0.87), (0.5, 0.79), (0.02, 0.87)]), fill=hex_rgb('#4C1D95') + (255,))
    d.polygon(pts([(0.02, 0.85), (0.5, 0.77), (0.98, 0.85), (0.98, 0.89), (0.5, 0.81), (0.02, 0.89)]), fill=hex_rgb('#F59E0B') + (255,))

    # left & right paper pages
    d.polygon(pts([(0.05, 0.27), (0.475, 0.19), (0.475, 0.75), (0.05, 0.83)]), fill=hex_rgb('#EAE2D3') + (255,))
    d.polygon(pts([(0.95, 0.27), (0.525, 0.19), (0.525, 0.75), (0.95, 0.83)]), fill=hex_rgb('#FBF7EF') + (255,))

    # spine crease
    sx = cx
    d.line([(sx, cy + (0.20 - 0.5) * H), (sx, cy + (0.76 - 0.5) * H)], fill=hex_rgb('#C7BCA9') + (255,), width=max(2, int(W * 0.012)))

    # writing lines on pages
    line_col = hex_rgb('#C5B9A6') + (255,)
    lw = max(2, int(W * 0.02))
    for k, frac in enumerate([0.36, 0.45, 0.54]):
        y0 = cy + (frac - 0.5) * H
        x_l = cx + (0.12 - 0.5) * W
        x_r = cx + (0.40 - 0.5) * W
        d.line([(x_l, y0), (x_r, y0 - W * 0.022)], fill=line_col, width=lw)
        x_r2 = cx + (0.60 - 0.5) * W
        x_r3 = cx + (0.88 - 0.5) * W
        if k < 2:
            d.line([(x_r2, y0 - W * 0.022), (x_r3, y0)], fill=line_col, width=lw)

    # padlock positioned slightly right of center over pages
    lcx = cx + 0.07 * W
    lcy = cy + 0.12 * H
    bw = 0.40 * W
    bh = 0.32 * H
    body_x0 = lcx - bw / 2
    body_y0 = lcy - bh / 2 + 0.05 * H
    body_x1 = lcx + bw / 2
    body_y1 = body_y0 + bh

    # shackle U-shape drawn as ring mask
    sh_outer = box(0.29 + 0.07, 0.04, 0.73 + 0.07, 0.56)
    # compute shackle coords relative to lcx/lcy directly for precision
    sh_w = 0.23 * W
    sh_x0 = lcx - sh_w / 2
    sh_x1 = lcx + sh_w / 2
    sh_top = body_y0 - 0.24 * H
    sh_bot = body_y0 + 0.03 * H
    sw = max(3, int(W * 0.055))

    shackle_layer = Image.new('RGBA', (S, S), (0, 0, 0, 0))
    shd = ImageDraw.Draw(shackle_layer)
    shd.arc((sh_x0, sh_top, sh_x1, sh_top + sh_w), start=180, end=360, fill=hex_rgb('#FCD34D') + (255,), width=sw)
    shd.line([(sh_x0, sh_top + sh_w / 2), (sh_x0, sh_bot)], fill=hex_rgb('#FCD34D') + (255,), width=sw)
    shd.line([(sh_x1, sh_top + sh_w / 2), (sh_x1, sh_bot)], fill=hex_rgb('#FBBF24') + (255,), width=sw)
    layer = Image.alpha_composite(layer, shackle_layer)
    d = ImageDraw.Draw(layer)

    # lock body with vertical amber gradient and rounded mask
    bw_px = int(math.ceil(body_x1 - body_x0))
    bh_px = int(math.ceil(body_y1 - body_y0))
    bgrad = np.zeros((bh_px, bw_px, 4), dtype=np.uint8)
    ct = np.array(hex_rgb('#FDE047'), dtype=np.float32)
    cb = np.array(hex_rgb('#F59E0B'), dtype=np.float32)
    for y in range(bh_px):
        t = y / max(1, bh_px - 1)
        bgrad[y, :, :3] = (ct * (1 - t) + cb * t).astype(np.uint8)
        bgrad[y, :, 3] = 255
    bimg = Image.fromarray(bgrad, 'RGBA')
    bmask = Image.new('L', (bw_px, bh_px), 0)
    ImageDraw.Draw(bmask).rounded_rectangle((0, 0, bw_px - 1, bh_px - 1), radius=int(W * 0.055), fill=255)
    # subtle body shadow
    bshadow = Image.new('RGBA', (S, S), (0, 0, 0, 0))
    ImageDraw.Draw(bshadow).rounded_rectangle((body_x0 + W * 0.012, body_y0 + W * 0.02, body_x1 + W * 0.012, body_y1 + W * 0.02), radius=int(W * 0.055), fill=(60, 25, 0, 80))
    bshadow = bshadow.filter(ImageFilter.GaussianBlur(W * 0.02))
    layer = Image.alpha_composite(layer, bshadow)
    layer.paste(bimg, (int(body_x0), int(body_y0)), bmask)
    d = ImageDraw.Draw(layer)

    # keyhole (dark violet)
    kh_col = hex_rgb('#3B0764') + (255,)
    kr = W * 0.046
    khy = body_y0 + bh * 0.42
    d.ellipse((lcx - kr, khy - kr, lcx + kr, khy + kr), fill=kh_col)
    d.polygon([(lcx - kr * 0.55, khy), (lcx + kr * 0.55, khy), (lcx + kr * 0.85, khy + bh * 0.28), (lcx - kr * 0.85, khy + bh * 0.28)], fill=kh_col)

    canvas.alpha_composite(layer)


def main():
    os.makedirs(ASSET_ICON_DIR, exist_ok=True)
    master = 512
    big = master * SS

    # 1. Full master icon with rounded corners
    bg = make_gradient_bg(big)
    draw_book_emblem(bg, emblem_w=big * 0.78, center_xy=(big * 0.50, big * 0.51))
    full_rgba = Image.new('RGBA', (big, big), (0, 0, 0, 0))
    mask = rounded_mask(big, int(big * 0.225))
    full_rgba.paste(bg, (0, 0), mask)
    master_icon = full_rgba.resize((master, master), Image.LANCZOS)
    master_icon.save(os.path.join(ASSET_ICON_DIR, 'app_icon.png'))

    # Also keep a 512 square (non-rounded transparent corners?) PNG inside res is fine.
    for dpi, px in [('mdpi', 48), ('hdpi', 72), ('xhdpi', 96), ('xxhdpi', 144), ('xxxhdpi', 192)]:
        out_dir = os.path.join(RES_DIR, f'mipmap-{dpi}')
        os.makedirs(out_dir, exist_ok=True)
        full_rgba.resize((px, px), Image.LANCZOS).save(os.path.join(out_dir, 'ic_launcher.png'))

    # 2. Adaptive foreground: emblem only within central safe zone on 108dp canvas
    fg_big = 108 * SS
    fg = Image.new('RGBA', (fg_big, fg_big), (0, 0, 0, 0))
    draw_book_emblem(fg, emblem_w=fg_big * 0.48, center_xy=(fg_big * 0.50, fg_big * 0.51))
    fg_master = fg.resize((432, 432), Image.LANCZOS)
    fg_master.save(os.path.join(ASSET_ICON_DIR, 'adaptive_foreground.png'))

    for dpi, px in [('mdpi', 108), ('hdpi', 162), ('xhdpi', 216), ('xxhdpi', 324), ('xxxhdpi', 432)]:
        out_dir = os.path.join(RES_DIR, f'mipmap-{dpi}')
        os.makedirs(out_dir, exist_ok=True)
        fg.resize((px, px), Image.LANCZOS).save(os.path.join(out_dir, 'ic_launcher_foreground.png'))

    # 3. Adaptive icon XML + gradient background drawable
    anydpi = os.path.join(RES_DIR, 'mipmap-anydpi-v26')
    os.makedirs(anydpi, exist_ok=True)
    adaptive_xml = '''<?xml version="1.0" encoding="utf-8"?>
<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">
    <background android:drawable="@drawable/ic_launcher_background" />
    <foreground android:drawable="@mipmap/ic_launcher_foreground" />
</adaptive-icon>
'''
    for name in ('ic_launcher.xml', 'ic_launcher_round.xml'):
        with open(os.path.join(anydpi, name), 'w', encoding='utf-8') as f:
            f.write(adaptive_xml)

    drawable_dir = os.path.join(RES_DIR, 'drawable')
    os.makedirs(drawable_dir, exist_ok=True)
    bg_xml = '''<?xml version="1.0" encoding="utf-8"?>
<shape xmlns:android="http://schemas.android.com/apk/res/android" android:shape="rectangle">
    <gradient
        android:type="linear"
        android:angle="135"
        android:startColor="#2E1065"
        android:centerColor="#5B21B6"
        android:endColor="#8B5CF6" />
</shape>
'''
    with open(os.path.join(drawable_dir, 'ic_launcher_background.xml'), 'w', encoding='utf-8') as f:
        f.write(bg_xml)

    # 4. Vector SVG source
    svg = '''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512" width="512" height="512">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0" stop-color="#2E1065"/>
      <stop offset="0.5" stop-color="#5B21B6"/>
      <stop offset="1" stop-color="#8B5CF6"/>
    </linearGradient>
    <linearGradient id="lock" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#FDE047"/>
      <stop offset="1" stop-color="#F59E0B"/>
    </linearGradient>
  </defs>
  <rect width="512" height="512" rx="115" fill="url(#bg)"/>
  <polygon points="82,232 230,205 230,445 82,470" fill="#EAE2D3"/>
  <polygon points="430,232 282,205 282,445 430,470" fill="#FBF7EF"/>
  <line x1="256" y1="212" x2="256" y2="445" stroke="#C7BCA9" stroke-width="6"/>
  <line x1="116" y1="285" x2="206" y2="272" stroke="#C5B9A6" stroke-width="9" stroke-linecap="round"/>
  <line x1="116" y1="330" x2="206" y2="318" stroke="#C5B9A6" stroke-width="9" stroke-linecap="round"/>
  <line x1="302" y1="272" x2="392" y2="285" stroke="#C5B9A6" stroke-width="9" stroke-linecap="round"/>
  <path d="M208 286 V222 a48 48 0 0 1 96 0 V286" fill="none" stroke="#FBBF24" stroke-width="26" stroke-linecap="round"/>
  <rect x="188" y="272" width="136" height="120" rx="26" fill="url(#lock)"/>
  <circle cx="256" cy="322" r="16" fill="#3B0764"/>
  <polygon points="248,326 264,326 270,356 242,356" fill="#3B0764"/>
</svg>
'''
    with open(os.path.join(ASSET_ICON_DIR, 'app_icon.svg'), 'w', encoding='utf-8') as f:
        f.write(svg)

    # 5. Circular-mask preview of adaptive icon to verify safe zone fit
    bg_preview = make_gradient_bg(432)
    fg_prev = fg.resize((432, 432), Image.LANCZOS)
    comp = Image.alpha_composite(bg_preview, fg_prev)
    cm = Image.new('L', (432, 432), 0)
    ImageDraw.Draw(cm).ellipse((0, 0, 431, 431), fill=255)
    prev_out = Image.new('RGBA', (432, 432), (240, 240, 245, 255))
    prev_out.paste(comp, (0, 0), cm)
    preview_out = os.path.join(MOBILE_DIR, 'build', 'icon_preview_circle.png')
    os.makedirs(os.path.dirname(preview_out), exist_ok=True)
    prev_out.save(preview_out)
    print('Generated launcher icons and assets OK')


if __name__ == '__main__':
    main()
