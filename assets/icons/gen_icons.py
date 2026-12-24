#!/usr/bin/env python3
"""Gera os icones dos apps (48x48 BMP32, supersampling 4x via PIL).

Estilo flat: quadrado arredondado com gradiente vertical, glifo
branco central e brilho suave no topo. Saidas:
  assets/icons/*.bmp                       (fontes versionadas)
  rootfs/aplicativos/<App>/resources/icon.bmp

Uso: python3 assets/icons/gen_icons.py
"""
import os, struct, sys

try:
    from PIL import Image, ImageChops, ImageDraw
except ImportError:
    sys.exit("PIL (Pillow) necessario: pip install pillow")

SS = 4
S = 48 * SS  # 192


def lerp(c1, c2, t):
    return tuple(int(round(c1[i] + (c2[i] - c1[i]) * t)) for i in range(3))


def base(top, bot):
    """Quadrado arredondado com gradiente vertical + brilho no topo."""
    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    grad = Image.new("RGBA", (S, S))
    gp = grad.load()
    for y in range(S):
        col = lerp(top, bot, y / (S - 1)) + (255,)
        for x in range(S):
            gp[x, y] = col
    mask = Image.new("L", (S, S), 0)
    ImageDraw.Draw(mask).rounded_rectangle([1, 1, S - 2, S - 2], radius=42, fill=255)
    img.paste(grad, (0, 0), mask)
    # brilho: metade superior esbranquicada com fade
    hl = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    hp = hl.load()
    for y in range(S // 2):
        a = int(46 * (1 - y / (S // 2)))
        for x in range(S):
            hp[x, y] = (255, 255, 255, a)
    hl.putalpha(ImageChops.multiply(hl.split()[3], mask))
    img.alpha_composite(hl, (0, 0))
    return img, ImageDraw.Draw(img)


def save_bmp32(img48, path):
    w, h = img48.size
    rgba = img48.tobytes()  # RGBA top-down
    row = w * 4
    img_size = row * h
    out = bytearray()
    out += struct.pack("<2sIHHI", b"BM", 54 + img_size, 0, 0, 54)
    out += struct.pack("<IiiHHIIiiII", 40, w, h, 1, 32, 0, img_size, 2835, 2835, 0, 0)
    for y in range(h - 1, -1, -1):  # bottom-up BGRA
        rd = rgba[y * row:(y + 1) * row]
        px = bytearray(row)
        px[0::4] = rd[2::4]; px[1::4] = rd[1::4]
        px[2::4] = rd[0::4]; px[3::4] = rd[3::4]
        out += px
    os.makedirs(os.path.dirname(path) or ".", exist_ok=True)
    with open(path, "wb") as f:
        f.write(out)
    print("ok:", path)


W = (255, 255, 255, 255)


def icon_arquivos():
    img, d = base((0x4A, 0x90, 0xE2), (0x2B, 0x6C, 0xB0))
    d.rounded_rectangle([34, 66, 158, 140], 10, fill=(220, 233, 248, 255))
    d.rounded_rectangle([34, 58, 92, 82], 8, fill=(220, 233, 248, 255))
    d.polygon([(28, 84), (164, 84), (154, 144), (38, 144)], fill=W)
    d.line([(38, 144), (154, 144)], fill=(190, 205, 225, 255), width=5)
    return img


def icon_editor():
    img, d = base((0xF2, 0x99, 0x4A), (0xE6, 0x7E, 0x22))
    d.rounded_rectangle([58, 34, 134, 158], 8, fill=W)
    d.polygon([(112, 34), (134, 56), (112, 56)], fill=(210, 215, 222, 255))
    for i, y in enumerate([74, 96, 118, 140]):
        x2 = 122 if i % 2 == 0 else 108
        d.rounded_rectangle([70, y, x2, y + 8], 4, fill=(170, 180, 195, 255))
    return img


def icon_calculadora():
    img, d = base((0x27, 0xAE, 0x60), (0x1E, 0x84, 0x49))
    d.rounded_rectangle([54, 30, 138, 162], 12, fill=W)
    d.rounded_rectangle([68, 46, 124, 76], 6, fill=(47, 53, 66, 255))
    for r in range(3):
        for c in range(3):
            cx, cy = 76 + c * 20, 98 + r * 22
            d.ellipse([cx - 8, cy - 8, cx + 8, cy + 8], fill=(150, 160, 175, 255))
    return img


def icon_configuracoes():
    img, d = base((0x3A, 0x43, 0x56), (0x23, 0x29, 0x36))
    knobs = [(72, (0x4D, 0xA3, 0xFF, 255)), (120, (0x34, 0xC7, 0x59, 255)),
             (90, (0xFF, 0x9F, 0x0A, 255))]
    for i, (kx, kc) in enumerate(knobs):
        y = 62 + i * 34
        d.rounded_rectangle([40, y, 152, y + 9], 4, fill=(255, 255, 255, 110))
        d.ellipse([kx - 13, y - 8, kx + 13, y + 17], fill=kc)
        d.ellipse([kx - 5, y, kx + 5, y + 9], fill=W)
    return img


def icon_instalador():
    img, d = base((0x2D, 0x9C, 0xDB), (0x22, 0x73, 0xA8))
    d.rectangle([86, 34, 106, 104], fill=W)
    d.polygon([(56, 94), (136, 94), (96, 142)], fill=W)
    d.rounded_rectangle([48, 150, 144, 162], 6, fill=(255, 255, 255, 230))
    return img


def icon_monitor():
    img, d = base((0x4A, 0x6F, 0xA5), (0x35, 0x50, 0x6E))
    pts = [(34, 104), (70, 104), (88, 62), (110, 138), (126, 104), (160, 104)]
    d.line(pts, fill=W, width=13, joint="curve")
    return img


def icon_terminal():
    img, d = base((0x2B, 0x2F, 0x36), (0x17, 0x19, 0x1D))
    d.line([(56, 62), (100, 97), (56, 132)], fill=(0x7E, 0xE7, 0x87, 255), width=15, joint="curve")
    d.rounded_rectangle([112, 120, 152, 134], 3, fill=(0x7E, 0xE7, 0x87, 255))
    return img


def icon_web():
    img, d = base((0x3B, 0x6F, 0xE0), (0x27, 0x49, 0xA8))
    d.ellipse([44, 44, 148, 148], outline=W, width=11)
    d.ellipse([70, 44, 122, 148], outline=W, width=9)
    d.line([(48, 88), (144, 88)], fill=W, width=9)
    d.line([(56, 122), (136, 122)], fill=W, width=8)
    return img


ICONS = {
    "arquivos": (icon_arquivos, "Arquivos"),
    "editor": (icon_editor, "Bloco de Notas"),
    "calculadora": (icon_calculadora, "Calculadora"),
    "configuracoes": (icon_configuracoes, "Configuracoes"),
    "instalador": (icon_instalador, "Instalador"),
    "monitor": (icon_monitor, "Monitor"),
    "terminal": (icon_terminal, "Terminal"),
    "web": (icon_web, "Web"),
}


def main():
    repo = os.path.join(os.path.dirname(__file__), "..", "..")
    for key, (fn, app) in ICONS.items():
        img192 = fn()
        img48 = img192.resize((48, 48), Image.LANCZOS)
        save_bmp32(img48, os.path.join(repo, "assets/icons", key + ".bmp"))
        save_bmp32(img48, os.path.join(repo, "rootfs/aplicativos", app, "resources/icon.bmp"))


if __name__ == "__main__":
    main()
