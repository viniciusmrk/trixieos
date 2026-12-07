#!/usr/bin/env python3
"""Regenera cursor_bitmap.h a partir de ~/Downloads/cursor.png.

Saida (copias identicas):
  user/cursor_bitmap.h            (cursor software do servidor)
  kernel/drivers/gpu/cursor_bitmap.h (cursor HW via plane CUR)

CUR_W x CUR_H = 12x19 (tamanho escolhido pelo usuario).
CURSOR_COV     = cobertura (alpha) por pixel, 0..255 (AA por area).
CURSOR_OUTLINE = forca da borda 0..255 (difusao de 1px a partir da
                 silhueta) — o cursor HW mistura branco->preto por
                 ela; o software usa como mascara de contorno.
"""
import os, subprocess, sys

SRC = os.path.expanduser("~/Downloads/cursor.png")
W, H = 12, 19
REPO = os.path.join(os.path.dirname(__file__), "..", "..")
OUTS = [
    os.path.join(REPO, "user", "cursor_bitmap.h"),
    os.path.join(REPO, "kernel", "drivers", "gpu", "cursor_bitmap.h"),
]

def cov_from_source():
    # 1) alpha em alta resolucao (apos trim), binariza a silhueta
    dim = subprocess.check_output(
        ["identify", "-format", "%wx%h", SRC]).decode().strip()
    # identify sem trim da o canvas; pegamos o trim via convert->info
    dim = subprocess.check_output(
        ["convert", SRC, "-trim", "+repage", "-format", "%wx%h", "info:"]).decode().strip()
    sw, sh = (int(v) for v in dim.split("x"))
    raw = subprocess.check_output(
        ["convert", SRC, "-trim", "+repage", "-depth", "8", "rgba:-"])
    if len(raw) != sw * sh * 4:
        sys.exit(f"convert retornou {len(raw)} bytes, esperado {sw*sh*4}")
    m = [[0] * sw for _ in range(sh)]  # mascara binaria 0/1
    for y in range(sh):
        base = y * sw * 4 + 3
        for x in range(sw):
            m[y][x] = 1 if raw[base + x * 4] > 16 else 0
    # 2) flood-fill do exterior sobre os zeros; resto (interior) = 1
    seen = [[False] * sw for _ in range(sh)]
    stack = []
    for x in range(sw):
        for y in (0, sh - 1):
            if not m[y][x] and not seen[y][x]:
                seen[y][x] = True; stack.append((x, y))
    for y in range(sh):
        for x in (0, sw - 1):
            if not m[y][x] and not seen[y][x]:
                seen[y][x] = True; stack.append((x, y))
    while stack:
        x, y = stack.pop()
        for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
            nx, ny = x + dx, y + dy
            if 0 <= nx < sw and 0 <= ny < sh and not m[ny][nx] and not seen[ny][nx]:
                seen[ny][nx] = True; stack.append((nx, ny))
    for y in range(sh):
        for x in range(sw):
            if not m[y][x] and not seen[y][x]:
                m[y][x] = 1
    # 3) downscale por area (imagem integral) p/ W x H -> cobertura
    integ = [[0] * (sw + 1) for _ in range(sh + 1)]
    for y in range(sh):
        rowsum = 0
        for x in range(sw):
            rowsum += m[y][x]
            integ[y + 1][x + 1] = integ[y][x + 1] + rowsum
    def rect_sum(x0, y0, x1, y1):
        return integ[y1][x1] - integ[y0][x1] - integ[y1][x0] + integ[y0][x0]
    cov = [[0] * W for _ in range(H)]
    for oy in range(H):
        y0 = int(oy * sh / H); y1 = max(y0 + 1, int((oy + 1) * sh / H))
        for ox in range(W):
            x0 = int(ox * sw / W); x1 = max(x0 + 1, int((ox + 1) * sw / W))
            area = (x1 - x0) * (y1 - y0)
            cov[oy][ox] = round(255 * rect_sum(x0, y0, x1, y1) / area) if area else 0
    return cov

def outline_strength(cov):
    def at(x, y):
        return cov[y][x] if 0 <= x < W and 0 <= y < H else 0
    b = [[0] * W for _ in range(H)]
    for y in range(H):
        for x in range(W):
            if cov[y][x] == 0:
                continue
            m = min(at(x - 1, y), at(x + 1, y), at(x, y - 1), at(x, y + 1))
            b[y][x] = round((255 - m) * cov[y][x] / 255.0)
    # difusao de 1px: vizinho forte poe metade da forca no interior
    b2 = [[0] * W for _ in range(H)]
    for y in range(H):
        for x in range(W):
            nb = 0
            for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                nx, ny = x + dx, y + dy
                if 0 <= nx < W and 0 <= ny < H:
                    nb = max(nb, b[ny][nx])
            b2[y][x] = max(b[y][x], nb // 2) if cov[y][x] else 0
    # Sem bordas pretas (pedido do usuario): forca da borda zerada,
    # seta branca pura com AA. TOOL: OUTLINE_FACTOR=1 restaura o contorno.
    OUTLINE_FACTOR = 0.0
    return [[round(v * OUTLINE_FACTOR) for v in row] for row in b2]

def emit(cov, out):
    lines = []
    lines.append("/* Cursor gerado de Downloads/cursor.png por assets/cursor/gen_cursor.py:")
    lines.append(" * silhueta %dx%d com AA por area. COV=cobertura 0..255;" % (W, H))
    lines.append(" * OUTLINE=forca da borda 0..255 (blend branco->preto no cursor HW). */")
    for name, arr in (("CURSOR_COV", cov), ("CURSOR_OUTLINE", out)):
        lines.append(f"static const unsigned char {name}[{H}][{W}] = {{")
        for y in range(H):
            lines.append("    {" + ",".join(str(v) for v in arr[y]) + "},")
        lines.append("};")
    return "\n".join(lines) + "\n"

def main():
    cov = cov_from_source()
    out = outline_strength(cov)
    text = emit(cov, out)
    for p in OUTS:
        with open(p, "w") as f:
            f.write(text)
        print("ok:", p)

if __name__ == "__main__":
    main()
