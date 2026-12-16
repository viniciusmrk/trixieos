```markdown

> **ATUALIZAÇÃO (dez/2026)**: o papel do BasicGfx mudou — ele deixou
> de ser o dono do framebuffer/present e hoje é o **executor de
> raster por CPU** (primitivas, texto, BMP, fila de render) atrás da
> fachada **IronGFX**, que é dona de framebuffer, damage, winbufs,
> present e flip (flip desligado por decisão). Com a GPU Intel bound,
> o `drv_init` do BasicGfx não roda. Estruturas `src/gfx/*.c` citadas
> abaixo foram portadas para `kernel/rust/basicgfx|irongfx`.
MANUAL COMPLETO DO DRIVER BASICGFX — TrixieOS

Este documento único contém todas as especificações do driver BasicGfx do TrixieOS. O BasicGfx é o **driver básico genérico de framebuffer** — papel equivalente ao Microsoft Basic Display Driver: expõe o framebuffer linear fornecido pelo firmware (GOP via Multiboot2 tag 8), buffers front/back, winbufs, dirty rectangles e apresentação. Ele é o caminho seguro que funciona em qualquer hardware com GOP, **sem prometer aceleração**.

A API de aceleração é o **IronGFX** (driver IGPU/BCS no hardware Intel; filas, fences e submissão em `kernel/drivers/gpu/igpu.h`). Desenho por CPU restante, BMP e primitivas básicas continuam disponíveis no BasicGfx como fallback; submissões de GPU, damage de envio e fences pertencem ao IronGFX. O driver é embutido no kernel e inicializado na Fase C do boot, após o kernel obter o framebuffer via Multiboot2 tag 8.

## 1. VISÃO GERAL E DECISÕES

O BasicGfx opera diretamente sobre o framebuffer linear fornecido pelo GRUB via Multiboot2 tag 8 (GOP em UEFI). O driver é embutido no kernel (não é módulo) e inicializado na Fase C do boot. Seu escopo é manter a exibição funcionando de forma genérica: framebuffer, double buffering, janelas/winbufs, fila básica e primitivas de desenho por CPU usadas como fallback. Aceleradores de hardware entram pela API IronGFX/IGPU, não por este driver.

Decisões registradas: BasicGfx é embutido no kernel. Framebuffer obtido via Multiboot2 tag 8 (sem VESA). Double buffering obrigatório. Dirty rectangles com merge. SSE2 para swap, fill e blending. Anti-aliasing em linhas e formas. Texto bitmap com 4-bit alpha e suporte a UTF-8 para acentos. Fonte PSF2 (Terminus) embutida no kernel.

## 2. ARQUITETURA E ESTRUTURA DE ARQUIVOS

O basicgfx é organizado em arquivos no kernel:

src/gfx/
├── basicgfx.c              ← núcleo: framebuffer, double buffer, dirty rects, swap
├── basicgfx.h              ← API pública (basicgfx_set_buffer, basicgfx_swap_buffers, etc.)
├── basicgfx_draw.c         ← primitivas: fill_rect, draw_line, fill_circle, fill_polygon
├── basicgfx_blend.c        ← blending: alpha, add, multiply, screen, overlay (SSE2)
├── basicgfx_text.c         ← texto: decodificação UTF-8, lookup PSF2, renderização
├── basicgfx_image.c        ← imagens: blit, blit_scaled (bilinear)
├── basicgfx_path.c         ← paths: Bézier, fill scanline
├── basicgfx_gradient.c     ← gradientes: linear, radial, dithering Bayer 4×4
├── basicgfx_aa.c           ← anti-aliasing: Wu (linhas), cobertura (formas)
└── font.c / font.h      ← fonte PSF2 (Terminus) embutida

## 3. FRAMEBUFFER E DOUBLE BUFFERING

O basicgfx recebe o framebuffer via Multiboot2 tag 8. O kernel lê a tag 8 (address, width, height, pitch, bpp, fb_type) e chama basicgfx_set_buffer(ptr, width, height, pitch). O basicgfx aloca um back buffer em RAM (via kmalloc) do tamanho pitch * height. Todas as operações de desenho são feitas no back buffer. O swap copia o back buffer para o front buffer (framebuffer) usando SSE2 (fast_memcpy). O double buffering elimina flicker e tearing.

A estrutura basicgfx_buffer_t contém: back_buffer (u32*), width, height, pitch, stride (pitch / 4). O stride é usado em todas as operações de desenho (nunca width). O front buffer é o framebuffer do GRUB (mapeado via mmio_map). O swap é chamado por basicgfx_swap_buffers().

## 4. DIRTY RECTANGLES

O basicgfx mantém um array de dirty rectangles (até 64) com merge por interseção. Quando uma primitiva é desenhada, ela marca a região afetada como dirty. No swap, apenas as regiões dirty são copiadas do back buffer para o front buffer. Isso reduz drasticamente o custo de swap em UIs parcialmente estáticas (calculadora, editor, terminal).

A estrutura gfx_rect_t contém x, y, w, h. As funções basicgfx_mark_dirty(x, y, w, h) e basicgfx_mark_dirty_all() são usadas. O merge é feito por interseção: se um novo rect intersecta um existente, eles são fundidos em um rect maior. O swap copia apenas os rects dirty. O fallback é tela cheia se o array estiver cheio.

## 5. SSE2 (SIMD) PARA DESEMPENHO

O basicgfx usa SSE2 para operações críticas: swap (fast_memcpy com movdqu), fill_rect (fast_fill_u32 com pshufd e movdqu), blending (pmulld, psrld, paddd). O SSE2 é garantido em x86_64. As funções são implementadas com inline asm (sem <emmintrin.h>) para ambiente freestanding. O ganho é de 3 a 10 vezes no swap e 5 a 20 vezes no fill em relação a loops pixel a pixel.

O fast_memcpy copia 64 bytes por iteração (4 movdqu). O fast_fill_u32 preenche 4 pixels por iteração (1 movdqu). O blending SSE2 processa 4 pixels por vez. Essas otimizações são obrigatórias para atingir 60 FPS em Full HD.

## 6. BLENDING E COMPOSITING

O basicgfx suporta modos de blending: NONE (cópia direta), ALPHA (src * a + dst * (1-a)), ADD, MULTIPLY, SCREEN, OVERLAY. O blending é feito com SSE2 para desempenho. O modo é definido por basicgfx_set_blend(mode, alpha). O blending é usado para sombras, transparências e compositing de janelas.

A estrutura gfx_blend_t define os modos. O blending é aplicado em todas as primitivas (fill_rect, blit, draw_text). O alpha é um valor de 0 a 255. O blending é feito no back buffer, e o resultado é copiado para o front buffer no swap.

## 7. ANTI-ALIASING

O basicgfx suporta anti-aliasing em linhas (Xiaolin Wu) e formas (cobertura parcial). As linhas diagonais ficam suaves, sem serrilhado. Os círculos e elipses têm bordas com alpha. Os cantos arredondados de retângulos são anti-aliased. O anti-aliasing é essencial para uma GUI moderna e agradável.

A função basicgfx_draw_line_aa implementa o algoritmo de Wu. A função basicgfx_fill_circle usa cobertura parcial na borda. A função basicgfx_fill_rounded_rect desenha cantos arredondados com AA. O custo é moderado (2 a 3 vezes o Bresenham), mas o ganho visual é enorme.

## 8. TEXTO E FONTE PSF2

O basicgfx usa uma fonte PSF2 (Terminus) embutida no kernel para renderizar texto. A fonte é carregada via objcopy e o símbolo _binary_font_psf_start aponta para os dados. A função basicgfx_draw_text recebe uma string UTF-8, decodifica para code points Unicode, e faz o lookup na tabela Unicode da PSF2 para encontrar o glifo. Os acentos do português (á, é, í, ó, ú, ã, õ, ç, à) são suportados. O fallback é '?' se o code point não estiver na tabela.

A decodificação UTF-8 é feita byte a byte: ASCII (1 byte), Latin-1 Supplement (2 bytes), outros (3 ou 4 bytes). A tabela Unicode da PSF2 mapeia code points para índices de glifos. A renderização usa basicgfx_blit para copiar o bitmap do glifo para o back buffer, com blending para o alpha (4-bit). O texto é renderizado com a cor especificada.

## 9. IMAGENS E BLIT

O basicgfx suporta imagens: blit (cópia direta), blit_scaled (escala bilinear). As imagens são representadas por gfx_image_t (pixels, width, height, pitch). O blit copia os pixels com blending opcional. O blit_scaled usa interpolação bilinear para escalar imagens (ícones, wallpapers). O formato de pixel é ARGB8888 (0xAARRGGBB).

O blit é usado para ícones (PNG convertidos para TGA ou carregados do ext3). O blit_scaled é usado para wallpapers e miniaturas. O basicgfx não decodifica PNG/JPEG diretamente; a GUI ou o kernel fornece os pixels já decodificados.

## 10. PATHS E GRADIENTES

O basicgfx suporta paths Bézier (cúbica e quádrupla) com preenchimento scanline. A estrutura gfx_path_t contém os pontos de controle. A função gfx_fill_path preenche o path com a cor atual. Os paths são usados para ícones vetoriais (futuro) e formas complexas.

Os gradientes (linear e radial) são desenhados com dithering Bayer 4×4 para eliminar banding. A função basicgfx_fill_gradient_linear preenche um retângulo com gradiente horizontal ou vertical. A função basicgfx_fill_gradient_radial preenche um círculo com gradiente radial. O dithering distribui o erro de arredondamento entre pixels vizinhos.

## 11. CURSOR E COMPOSITING

O basicgfx suporta cursor de mouse com alpha (máscara 8-bit). O cursor é desenhado no back buffer como um sprite com blending. A posição do cursor é atualizada pelo driver de mouse (PS/2 ou USB HID). O cursor é incluído na dirty rect para ser copiado no swap. O cursor pode ter sombra suave (opcional).

O compositing de janelas é feito pela GUI (não pelo basicgfx). A GUI usa as primitivas do basicgfx para desenhar as janelas, sombras e sobreposições. O basicgfx fornece o blending e o double buffering para que a GUI possa compor as camadas.

## 12. API PÚBLICA

A API do basicgfx é definida em basicgfx.h. As funções principais são:

basicgfx_set_buffer(u32 *ptr, u32 w, u32 h, u32 pitch) — configura o framebuffer.
basicgfx_swap_buffers(void) — copia o back buffer para o front buffer.
basicgfx_mark_dirty(x, y, w, h) — marca uma região como dirty.
basicgfx_clear(color) — limpa a tela.
basicgfx_put_pixel(x, y, color) — desenha um pixel.
basicgfx_fill_rect(x, y, w, h, color) — preenche um retângulo.
basicgfx_fill_circle(cx, cy, r, color) — preenche um círculo.
basicgfx_draw_line(x0, y0, x1, y1, color) — desenha uma linha.
basicgfx_draw_line_aa(x0, y0, x1, y1, color) — desenha uma linha com AA.
basicgfx_fill_gradient_linear(x, y, w, h, c0, c1, horizontal) — gradiente linear.
basicgfx_fill_gradient_radial(cx, cy, r, c0, c1) — gradiente radial.
basicgfx_draw_text(x, y, str) — desenha texto (UTF-8, PSF2).
basicgfx_draw_image(img, x, y) — desenha uma imagem (blit).
basicgfx_blit_scaled(img, x, y, dw, dh) — desenha uma imagem escalada.
basicgfx_set_blend(mode, alpha) — define o modo de blending.
basicgfx_set_clip(x, y, w, h) — define a região de clipping.

## 13. DESEMPENHO E METAS

O basicgfx deve atingir 60 FPS em Full HD (1920x1080) em hardware moderno (i3-4005U ou superior). Para isso, as seguintes otimizações são obrigatórias: SSE2 no swap (fast_memcpy), SSE2 no fill (fast_fill_u32), dirty rectangles com merge, cache de glifos (fonte PSF2 pré-renderizada), e stride dinâmico (pitch / 4). O swap de Full HD (1920x1080x4 = 8 MiB) deve levar menos de 2 ms com SSE2.

As metas de desempenho são: swap < 2 ms (Full HD), fill_rect < 0,5 ms (Full HD), draw_text < 0,1 ms por caractere, blit_scaled < 1 ms (ícone 64x64). O basicgfx deve ser capaz de desenhar a GUI completa (barra de tarefas, menu iniciar, 3 janelas) em menos de 5 ms por frame.

## 14. CRITÉRIOS DE ACEITE

O basicgfx compila sem warnings com -Wall -Wextra. O framebuffer é configurado corretamente via basicgfx_set_buffer (width, height, pitch, stride). O double buffering funciona (sem flicker). O swap com SSE2 atinge a meta de desempenho. Os dirty rectangles reduzem o custo de swap em UIs parcialmente estáticas. O blending SSE2 funciona (alpha, add, multiply, screen, overlay). O anti-aliasing de linhas (Wu) e formas (cobertura) funciona. O texto é renderizado com fonte PSF2, com suporte a acentos (á, é, í, ó, ú, ã, õ, ç, à). As imagens são renderizadas com blit e blit_scaled. Os gradientes têm dithering (sem banding). O cursor com alpha é desenhado corretamente.

## 15. RISCOS E LIMITAÇÕES

Sem SSE2: desempenho insuficiente; mitigação: SSE2 é obrigatório em x86_64. Sem double buffering: flicker; mitigação: double buffering é obrigatório. Sem dirty rects: swap caro; mitigação: dirty rects com merge. Fonte PSF2 sem acentos: português quebrado; mitigação: usar Terminus (tem acentos). Texto sem cache: lento; mitigação: cache de glifos. Resolução fixa: não suporta múltiplas resoluções; mitigação: stride dinâmico. Sem anti-aliasing: GUI serrilhada; mitigação: Wu e cobertura. Sem dithering: banding em gradientes; mitigação: Bayer 4×4.

## 16. ROADMAP DO BASICGFX

Fase 5.0: basicgfx básico (framebuffer, double buffer, put_pixel, fill_rect, draw_line). Fase 5.1: SSE2 (swap, fill), dirty rects. Fase 5.2: blending (alpha), anti-aliasing (Wu). Fase 5.3: texto (PSF2, UTF-8, acentos). Fase 5.4: imagens (blit, blit_scaled). Fase 5.5: gradientes (linear, radial, dithering). Fase 5.6: paths (Bézier, fill scanline). Fase 5.7: cursor com alpha. Fase 6.0: GUI (barra de tarefas, menu iniciar, janelas) sobre o basicgfx.

## 17. ADRs DO BASICGFX

BASICGFX-1: basicgfx embutido no kernel (não módulo). BASICGFX-2: framebuffer via Multiboot2 tag 8 (sem VESA). BASICGFX-3: double buffering obrigatório. BASICGFX-4: dirty rectangles com merge (até 64). BASICGFX-5: SSE2 obrigatório (swap, fill, blending). BASICGFX-6: stride dinâmico (pitch / 4, nunca width). BASICGFX-7: anti-aliasing (Wu para linhas, cobertura para formas). BASICGFX-8: texto com fonte PSF2 (Terminus), UTF-8, acentos. BASICGFX-9: imagens com blit e blit_scaled (bilinear). BASICGFX-10: gradientes com dithering Bayer 4×4. BASICGFX-11: cursor com alpha (máscara 8-bit). BASICGFX-12: meta de 60 FPS em Full HD.

Fim do documento.
```
