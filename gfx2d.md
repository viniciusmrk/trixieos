```markdown
MANUAL COMPLETO DO DRIVER GFX2D — TrixieOS

Este documento único contém todas as especificações do driver gfx2d do TrixieOS. O gfx2d é o núcleo da camada gráfica, responsável por framebuffer, double buffering, dirty rectangles, blending, anti-aliasing, texto e imagens. O driver é embutido no kernel e inicializado na Fase C do boot, após o kernel obter o framebuffer via Multiboot2 tag 8. O manual cobre arquitetura, API, desempenho, funcionalidades e critérios de aceite.

## 1. VISÃO GERAL E DECISÕES

O gfx2d é o driver gráfico fundamental do TrixieOS. Ele opera diretamente sobre o framebuffer linear fornecido pelo GRUB via Multiboot2 tag 8 (GOP em UEFI). O driver é embutido no kernel (não é módulo) e inicializado na Fase C do boot. O gfx2d é responsável por toda a renderização 2D do sistema: janelas, barra de tarefas, menu iniciar, terminal e ícones. A GUI e o terminal são construídos sobre as primitivas do gfx2d. O driver usa stride dinâmico (pitch / 4) e nunca assume uma resolução fixa, suportando múltiplas resoluções (Full HD, HD, 1366x768, 1024x768).

Decisões registradas: gfx2d é embutido no kernel. Framebuffer obtido via Multiboot2 tag 8 (sem VESA). Double buffering obrigatório. Dirty rectangles com merge. SSE2 para swap, fill e blending. Anti-aliasing em linhas e formas. Texto bitmap com 4-bit alpha e suporte a UTF-8 para acentos. Fonte PSF2 (Terminus) embutida no kernel.

## 2. ARQUITETURA E ESTRUTURA DE ARQUIVOS

O gfx2d é organizado em arquivos no kernel:

src/gfx/
├── gfx2d.c              ← núcleo: framebuffer, double buffer, dirty rects, swap
├── gfx2d.h              ← API pública (gfx2d_set_buffer, gfx2d_swap_buffers, etc.)
├── gfx2d_draw.c         ← primitivas: fill_rect, draw_line, fill_circle, fill_polygon
├── gfx2d_blend.c        ← blending: alpha, add, multiply, screen, overlay (SSE2)
├── gfx2d_text.c         ← texto: decodificação UTF-8, lookup PSF2, renderização
├── gfx2d_image.c        ← imagens: blit, blit_scaled (bilinear)
├── gfx2d_path.c         ← paths: Bézier, fill scanline
├── gfx2d_gradient.c     ← gradientes: linear, radial, dithering Bayer 4×4
├── gfx2d_aa.c           ← anti-aliasing: Wu (linhas), cobertura (formas)
└── font.c / font.h      ← fonte PSF2 (Terminus) embutida

## 3. FRAMEBUFFER E DOUBLE BUFFERING

O gfx2d recebe o framebuffer via Multiboot2 tag 8. O kernel lê a tag 8 (address, width, height, pitch, bpp, fb_type) e chama gfx2d_set_buffer(ptr, width, height, pitch). O gfx2d aloca um back buffer em RAM (via kmalloc) do tamanho pitch * height. Todas as operações de desenho são feitas no back buffer. O swap copia o back buffer para o front buffer (framebuffer) usando SSE2 (fast_memcpy). O double buffering elimina flicker e tearing.

A estrutura gfx2d_buffer_t contém: back_buffer (u32*), width, height, pitch, stride (pitch / 4). O stride é usado em todas as operações de desenho (nunca width). O front buffer é o framebuffer do GRUB (mapeado via mmio_map). O swap é chamado por gfx2d_swap_buffers().

## 4. DIRTY RECTANGLES

O gfx2d mantém um array de dirty rectangles (até 64) com merge por interseção. Quando uma primitiva é desenhada, ela marca a região afetada como dirty. No swap, apenas as regiões dirty são copiadas do back buffer para o front buffer. Isso reduz drasticamente o custo de swap em UIs parcialmente estáticas (calculadora, editor, terminal).

A estrutura gfx_rect_t contém x, y, w, h. As funções gfx2d_mark_dirty(x, y, w, h) e gfx2d_mark_dirty_all() são usadas. O merge é feito por interseção: se um novo rect intersecta um existente, eles são fundidos em um rect maior. O swap copia apenas os rects dirty. O fallback é tela cheia se o array estiver cheio.

## 5. SSE2 (SIMD) PARA DESEMPENHO

O gfx2d usa SSE2 para operações críticas: swap (fast_memcpy com movdqu), fill_rect (fast_fill_u32 com pshufd e movdqu), blending (pmulld, psrld, paddd). O SSE2 é garantido em x86_64. As funções são implementadas com inline asm (sem <emmintrin.h>) para ambiente freestanding. O ganho é de 3 a 10 vezes no swap e 5 a 20 vezes no fill em relação a loops pixel a pixel.

O fast_memcpy copia 64 bytes por iteração (4 movdqu). O fast_fill_u32 preenche 4 pixels por iteração (1 movdqu). O blending SSE2 processa 4 pixels por vez. Essas otimizações são obrigatórias para atingir 60 FPS em Full HD.

## 6. BLENDING E COMPOSITING

O gfx2d suporta modos de blending: NONE (cópia direta), ALPHA (src * a + dst * (1-a)), ADD, MULTIPLY, SCREEN, OVERLAY. O blending é feito com SSE2 para desempenho. O modo é definido por gfx2d_set_blend(mode, alpha). O blending é usado para sombras, transparências e compositing de janelas.

A estrutura gfx_blend_t define os modos. O blending é aplicado em todas as primitivas (fill_rect, blit, draw_text). O alpha é um valor de 0 a 255. O blending é feito no back buffer, e o resultado é copiado para o front buffer no swap.

## 7. ANTI-ALIASING

O gfx2d suporta anti-aliasing em linhas (Xiaolin Wu) e formas (cobertura parcial). As linhas diagonais ficam suaves, sem serrilhado. Os círculos e elipses têm bordas com alpha. Os cantos arredondados de retângulos são anti-aliased. O anti-aliasing é essencial para uma GUI moderna e agradável.

A função gfx2d_draw_line_aa implementa o algoritmo de Wu. A função gfx2d_fill_circle usa cobertura parcial na borda. A função gfx2d_fill_rounded_rect desenha cantos arredondados com AA. O custo é moderado (2 a 3 vezes o Bresenham), mas o ganho visual é enorme.

## 8. TEXTO E FONTE PSF2

O gfx2d usa uma fonte PSF2 (Terminus) embutida no kernel para renderizar texto. A fonte é carregada via objcopy e o símbolo _binary_font_psf_start aponta para os dados. A função gfx2d_draw_text recebe uma string UTF-8, decodifica para code points Unicode, e faz o lookup na tabela Unicode da PSF2 para encontrar o glifo. Os acentos do português (á, é, í, ó, ú, ã, õ, ç, à) são suportados. O fallback é '?' se o code point não estiver na tabela.

A decodificação UTF-8 é feita byte a byte: ASCII (1 byte), Latin-1 Supplement (2 bytes), outros (3 ou 4 bytes). A tabela Unicode da PSF2 mapeia code points para índices de glifos. A renderização usa gfx2d_blit para copiar o bitmap do glifo para o back buffer, com blending para o alpha (4-bit). O texto é renderizado com a cor especificada.

## 9. IMAGENS E BLIT

O gfx2d suporta imagens: blit (cópia direta), blit_scaled (escala bilinear). As imagens são representadas por gfx_image_t (pixels, width, height, pitch). O blit copia os pixels com blending opcional. O blit_scaled usa interpolação bilinear para escalar imagens (ícones, wallpapers). O formato de pixel é ARGB8888 (0xAARRGGBB).

O blit é usado para ícones (PNG convertidos para TGA ou carregados do ext3). O blit_scaled é usado para wallpapers e miniaturas. O gfx2d não decodifica PNG/JPEG diretamente; a GUI ou o kernel fornece os pixels já decodificados.

## 10. PATHS E GRADIENTES

O gfx2d suporta paths Bézier (cúbica e quádrupla) com preenchimento scanline. A estrutura gfx_path_t contém os pontos de controle. A função gfx_fill_path preenche o path com a cor atual. Os paths são usados para ícones vetoriais (futuro) e formas complexas.

Os gradientes (linear e radial) são desenhados com dithering Bayer 4×4 para eliminar banding. A função gfx2d_fill_gradient_linear preenche um retângulo com gradiente horizontal ou vertical. A função gfx2d_fill_gradient_radial preenche um círculo com gradiente radial. O dithering distribui o erro de arredondamento entre pixels vizinhos.

## 11. CURSOR E COMPOSITING

O gfx2d suporta cursor de mouse com alpha (máscara 8-bit). O cursor é desenhado no back buffer como um sprite com blending. A posição do cursor é atualizada pelo driver de mouse (PS/2 ou USB HID). O cursor é incluído na dirty rect para ser copiado no swap. O cursor pode ter sombra suave (opcional).

O compositing de janelas é feito pela GUI (não pelo gfx2d). A GUI usa as primitivas do gfx2d para desenhar as janelas, sombras e sobreposições. O gfx2d fornece o blending e o double buffering para que a GUI possa compor as camadas.

## 12. API PÚBLICA

A API do gfx2d é definida em gfx2d.h. As funções principais são:

gfx2d_set_buffer(u32 *ptr, u32 w, u32 h, u32 pitch) — configura o framebuffer.
gfx2d_swap_buffers(void) — copia o back buffer para o front buffer.
gfx2d_mark_dirty(x, y, w, h) — marca uma região como dirty.
gfx2d_clear(color) — limpa a tela.
gfx2d_put_pixel(x, y, color) — desenha um pixel.
gfx2d_fill_rect(x, y, w, h, color) — preenche um retângulo.
gfx2d_fill_circle(cx, cy, r, color) — preenche um círculo.
gfx2d_draw_line(x0, y0, x1, y1, color) — desenha uma linha.
gfx2d_draw_line_aa(x0, y0, x1, y1, color) — desenha uma linha com AA.
gfx2d_fill_gradient_linear(x, y, w, h, c0, c1, horizontal) — gradiente linear.
gfx2d_fill_gradient_radial(cx, cy, r, c0, c1) — gradiente radial.
gfx2d_draw_text(x, y, str) — desenha texto (UTF-8, PSF2).
gfx2d_draw_image(img, x, y) — desenha uma imagem (blit).
gfx2d_blit_scaled(img, x, y, dw, dh) — desenha uma imagem escalada.
gfx2d_set_blend(mode, alpha) — define o modo de blending.
gfx2d_set_clip(x, y, w, h) — define a região de clipping.

## 13. DESEMPENHO E METAS

O gfx2d deve atingir 60 FPS em Full HD (1920x1080) em hardware moderno (i3-4005U ou superior). Para isso, as seguintes otimizações são obrigatórias: SSE2 no swap (fast_memcpy), SSE2 no fill (fast_fill_u32), dirty rectangles com merge, cache de glifos (fonte PSF2 pré-renderizada), e stride dinâmico (pitch / 4). O swap de Full HD (1920x1080x4 = 8 MiB) deve levar menos de 2 ms com SSE2.

As metas de desempenho são: swap < 2 ms (Full HD), fill_rect < 0,5 ms (Full HD), draw_text < 0,1 ms por caractere, blit_scaled < 1 ms (ícone 64x64). O gfx2d deve ser capaz de desenhar a GUI completa (barra de tarefas, menu iniciar, 3 janelas) em menos de 5 ms por frame.

## 14. CRITÉRIOS DE ACEITE

O gfx2d compila sem warnings com -Wall -Wextra. O framebuffer é configurado corretamente via gfx2d_set_buffer (width, height, pitch, stride). O double buffering funciona (sem flicker). O swap com SSE2 atinge a meta de desempenho. Os dirty rectangles reduzem o custo de swap em UIs parcialmente estáticas. O blending SSE2 funciona (alpha, add, multiply, screen, overlay). O anti-aliasing de linhas (Wu) e formas (cobertura) funciona. O texto é renderizado com fonte PSF2, com suporte a acentos (á, é, í, ó, ú, ã, õ, ç, à). As imagens são renderizadas com blit e blit_scaled. Os gradientes têm dithering (sem banding). O cursor com alpha é desenhado corretamente.

## 15. RISCOS E LIMITAÇÕES

Sem SSE2: desempenho insuficiente; mitigação: SSE2 é obrigatório em x86_64. Sem double buffering: flicker; mitigação: double buffering é obrigatório. Sem dirty rects: swap caro; mitigação: dirty rects com merge. Fonte PSF2 sem acentos: português quebrado; mitigação: usar Terminus (tem acentos). Texto sem cache: lento; mitigação: cache de glifos. Resolução fixa: não suporta múltiplas resoluções; mitigação: stride dinâmico. Sem anti-aliasing: GUI serrilhada; mitigação: Wu e cobertura. Sem dithering: banding em gradientes; mitigação: Bayer 4×4.

## 16. ROADMAP DO GFX2D

Fase 5.0: gfx2d básico (framebuffer, double buffer, put_pixel, fill_rect, draw_line). Fase 5.1: SSE2 (swap, fill), dirty rects. Fase 5.2: blending (alpha), anti-aliasing (Wu). Fase 5.3: texto (PSF2, UTF-8, acentos). Fase 5.4: imagens (blit, blit_scaled). Fase 5.5: gradientes (linear, radial, dithering). Fase 5.6: paths (Bézier, fill scanline). Fase 5.7: cursor com alpha. Fase 6.0: GUI (barra de tarefas, menu iniciar, janelas) sobre o gfx2d.

## 17. ADRs DO GFX2D

GFX2D-1: gfx2d embutido no kernel (não módulo). GFX2D-2: framebuffer via Multiboot2 tag 8 (sem VESA). GFX2D-3: double buffering obrigatório. GFX2D-4: dirty rectangles com merge (até 64). GFX2D-5: SSE2 obrigatório (swap, fill, blending). GFX2D-6: stride dinâmico (pitch / 4, nunca width). GFX2D-7: anti-aliasing (Wu para linhas, cobertura para formas). GFX2D-8: texto com fonte PSF2 (Terminus), UTF-8, acentos. GFX2D-9: imagens com blit e blit_scaled (bilinear). GFX2D-10: gradientes com dithering Bayer 4×4. GFX2D-11: cursor com alpha (máscara 8-bit). GFX2D-12: meta de 60 FPS em Full HD.

Fim do documento.
```
