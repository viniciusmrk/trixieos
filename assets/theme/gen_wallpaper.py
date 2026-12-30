#!/usr/bin/env python3
"""Gera o wallpaper do TrixieOS (1366x768, BMP32 bottom-up BGRA).

Uso: python3 assets/theme/gen_wallpaper.py [saida.bmp]
Padrao: rootfs/system/temas/padrao/wallpaper.bmp (o build-disk.sh
gera direto no stage). Se assets/theme/trixie-source.jpeg existir,
faz cover/crop central dessa imagem; caso contrario usa o desenho
geometrico simetrico procedural via poligonos do ImageMagick.
Preview em build/qemu/wall-prew.png.
"""
import os, struct, subprocess, sys

W, H = 1366, 768
CX, CY = 683, 350
SOURCE = os.path.join(os.path.dirname(__file__), "trixie-source.jpeg")

def P(dx, dy):
    return (CX + dx, CY + dy)

def mir(poly):
    return [(2 * CX - x, y) for (x, y) in poly]

def polys():
    out = []  # (cor, pontos) em ordem de pintura
    def both(cor, pts):
        out.append((cor, pts))
        out.append((cor, mir(pts)))
    # orelhas (atras da cabeca)
    both("#C85F24", [P(110, -140), P(245, -325), P(262, -70)])
    both("#4A2C1C", [P(218, -262), P(245, -325), P(252, -225)])
    both("#8A4A2A", [P(152, -150), P(230, -255), P(235, -125)])
    # cabeca
    out.append(("#E87F33", [P(-120, -150), P(120, -150), P(238, -40), P(258, 85),
                            P(195, 205), P(85, 278), P(-85, 278), P(-195, 205),
                            P(-258, 85), P(-238, -40)]))
    # testa (faceta clara)
    out.append(("#F39A52", [P(-120, -150), P(120, -150), P(58, -14), P(-58, -14)]))
    # laterais da bochecha (faceta)
    both("#DF772F", [P(238, -40), P(258, 85), P(150, 55), P(128, -70)])
    # bochechas brancas
    both("#F5EBDC", [P(128, -70), P(258, 85), P(195, 205), P(118, 208), P(66, 80)])
    # focinho/queixo branco central
    out.append(("#FBF5EA", [P(-98, 118), P(98, 118), P(82, 278), P(-82, 278)]))
    # nariz
    out.append(("#2B2320", [P(-50, 148), P(50, 148), P(36, 186), P(12, 200),
                            P(-12, 200), P(-36, 186)]))
    # olhos + brilho
    both("#241D18", [P(68, -28), P(104, -46), P(154, -32), P(162, -12), P(122, 0), P(76, -10)])
    both("#FFFFFF", [P(117, -33), P(127, -33), P(130, -28), P(127, -23), P(117, -23), P(114, -28)])
    return out

def build_args(output):
    args = ["convert", "-size", f"{W}x{H}", "gradient:#1A2340-#0B1421",
            "-fill", "rgba(232,127,51,0.50)",
            "-draw", f"ellipse {CX},{CY + 10} 430,350 0,360",
            "-blur", "0x45"]
    for cor, pts in polys():
        args += ["-fill", cor, "-draw",
                 "polygon " + " ".join(f"{x},{y}" for x, y in pts)]
    args += ["-depth", "8", output]
    return args

def build_source_args(output):
    # cover proporcional (resize para cobrir + crop central) a 1366x768
    return ["convert", SOURCE, "-resize", f"{W}x{H}^", "-gravity", "center",
            "-extent", f"{W}x{H}", "-alpha", "set", "-depth", "8", output]

def write_bmp32(path, rgba_top_down):
    row = W * 4
    img = row * H
    out = bytearray()
    out += struct.pack("<2sIHHI", b"BM", 54 + img, 0, 0, 54)
    out += struct.pack("<IiiHHIIiiII", 40, W, H, 1, 32, 0, img, 2835, 2835, 0, 0)
    for y in range(H - 1, -1, -1):  # BMP bottom-up
        rd = rgba_top_down[y * row:(y + 1) * row]
        px = bytearray(row)
        px[0::4] = rd[2::4]; px[1::4] = rd[1::4]
        px[2::4] = rd[0::4]; px[3::4] = rd[3::4]
        out += px
    d = os.path.dirname(path)
    if d:
        os.makedirs(d, exist_ok=True)
    with open(path, "wb") as f:
        f.write(out)

def make_bmp(builder, dst):
    raw = subprocess.check_output(builder("rgba:-"))
    if len(raw) != W * H * 4:
        sys.exit(f"convert retornou {len(raw)} bytes, esperado {W*H*4}")
    write_bmp32(dst, raw)

def main():
    repo = os.path.join(os.path.dirname(__file__), "..", "..")
    dst = sys.argv[1] if len(sys.argv) > 1 else os.path.join(
        repo, "rootfs", "system", "temas", "padrao", "wallpaper.bmp")
    using_source = os.path.isfile(SOURCE)
    builder = build_source_args if using_source else build_args
    make_bmp(builder, dst)
    print("ok:", dst, f"{W}x{H}", "(jpeg)" if using_source else "(procedural)")
    prev_dir = os.path.join(repo, "build", "qemu")
    os.makedirs(prev_dir, exist_ok=True)
    subprocess.check_call(builder(os.path.join(prev_dir, "wall-prew.png")))
    print("preview: build/qemu/wall-prew.png")

if __name__ == "__main__":
    main()
