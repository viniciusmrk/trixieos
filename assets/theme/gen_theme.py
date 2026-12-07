#!/usr/bin/env python3
"""Gera os assets BMP32 do tema padrao do TrixieOS:
   /sistema/temas/padrao/{titlebar,winbg}-{a,i}.bmp

Mesmo padrao dos icones: fonte e este gerador; os BMPs gerados
vao para o rootfs versionado e sao copiados para a imagem.
Rodar da raiz do repo:  python3 assets/theme/gen_theme.py
"""
import math, os, struct, sys

OUT = os.path.join(os.path.dirname(__file__), "..", "..", "rootfs", "sistema", "temas", "padrao")
SS = 4  # supersampling p/ AA das bordas

def lerp(c1, c2, t):
    return tuple(int(round(c1[i] + (c2[i] - c1[i]) * t)) for i in range(3))

def sdf_round_rect(px, py, w, h, r):
    """Distancia com sinal ao retangulo arredondado (negativo dentro)."""
    cx, cy = w / 2.0, h / 2.0
    qx = abs(px - cx) - (cx - r)
    qy = abs(py - cy) - (cy - r)
    ax = max(qx, 0.0); ay = max(qy, 0.0)
    return math.hypot(ax, ay) + min(max(qx, qy), 0.0) - r

def render(path, w, h, top_r, bot_r, top_fill, bot_fill, border=None, border_w=2.0, bottom_line=None):
    # pixels finais (top-down): (r,g,b,a)
    px = []
    for y in range(h):
        t = (y / (h - 1)) if h > 1 else 0.0
        fill = lerp(top_fill, bot_fill, t)
        row = []
        for x in range(w):
            r_acc = g_acc = b_acc = a_acc = 0.0
            for sy in range(SS):
                for sx in range(SS):
                    X = x + (sx + 0.5) / SS
                    Y = y + (sy + 0.5) / SS
                    r_top = top_r if Y < h / 2 else bot_r
                    d = sdf_round_rect(X, Y, w, h, r_top)
                    if d >= 0:
                        continue
                    col = fill
                    if border is not None and d >= -border_w:
                        col = border
                    if bottom_line is not None and y == h - 1:
                        col = bottom_line
                    r_acc += col[0]; g_acc += col[1]; b_acc += col[2]; a_acc += 1.0
            n = SS * SS
            a = a_acc / n
            if a <= 0:
                row.append((0, 0, 0, 0))
            else:
                row.append((int(round(r_acc / a_acc)), int(round(g_acc / a_acc)),
                            int(round(b_acc / a_acc)), int(round(a * 255))))
        px.append(row)
    write_bmp32(path, w, h, px)
    print("ok:", path, f"{w}x{h}")

def write_bmp32(path, w, h, px_top_down):
    # BMP32 bottom-up, BGRA por pixel
    row_bytes = w * 4
    img_size = row_bytes * h
    file_size = 14 + 40 + img_size
    out = bytearray()
    out += struct.pack("<2sIHHI", b"BM", file_size, 0, 0, 54)
    out += struct.pack("<IiiHHIIiiII", 40, w, h, 1, 32, 0, img_size, 2835, 2835, 0, 0)
    for y in range(h - 1, -1, -1):  # bottom-up
        for (r, g, b, a) in px_top_down[y]:
            out += bytes((b, g, r, a))
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(out)

def main():
    # titlebar: solido (casa com o fundo do texto), cantos de cima r9, base reta.
    # sdf usa mesmo raio p/ os 4 cantos; p/ base reta usamos truque: renderiza
    # com r=9 e depois forca alpha=255 nas linhas de baixo ate a borda lateral
    # sera refeito abaixo via parametro bot_r=0.01 (quase reto).
    render(os.path.join(OUT, "titlebar-a.bmp"), 1024, 34, 10, 0.01,
           (0x2B, 0x34, 0x44), (0x2B, 0x34, 0x44))
    render(os.path.join(OUT, "titlebar-i.bmp"), 1024, 34, 10, 0.01,
           (0x20, 0x24, 0x2C), (0x20, 0x24, 0x2C))
    # winbg: gradiente vertical + borda assada (r7 no asset ~ r10 na janela)
    render(os.path.join(OUT, "winbg-a.bmp"), 512, 512, 7, 7,
           (0x1F, 0x21, 0x25), (0x1A, 0x1C, 0x20), border=(0x4A, 0x55, 0x65), border_w=1.0)
    render(os.path.join(OUT, "winbg-i.bmp"), 512, 512, 7, 7,
           (0x1A, 0x1D, 0x24), (0x15, 0x18, 0x1F), border=(0x2E, 0x34, 0x40), border_w=1.0)
    # barra superior: gradiente + linha de destaque assada na ultima linha
    render(os.path.join(OUT, "topbar.bmp"), 1024, 24, 0.01, 0.01,
           (0x10, 0x12, 0x16), (0x0C, 0x0E, 0x12), bottom_line=(0x2E, 0x34, 0x40))
    # dock: cantos r15 + borda assada
    render(os.path.join(OUT, "dock.bmp"), 512, 64, 15, 15,
           (0x14, 0x18, 0x21), (0x10, 0x14, 0x1B), border=(0x3A, 0x43, 0x52), border_w=2.0)

if __name__ == "__main__":
    main()
