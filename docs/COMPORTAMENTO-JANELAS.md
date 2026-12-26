# Comportamento das Janelas — TrixieOS no estilo Windows 11

Este documento define a aparência e o comportamento das janelas do
TrixieOS no estilo Windows 11 (escuro, neutro, flat). Motivação: as
implementações anteriores pareciam "modo terminal" — quadrados rígidos
com titlebar em gradiente azulado e linha de acento berrante. O alvo é
a linguagem visual do Windows 11: material Mica (titlebar flat neutra),
bordas sutis, sombra suave, cantos arredondados (quando o pipeline
permitir) e snap layouts.

## Restrições inegociáveis (decisões do usuário)

- **Botões de janela À ESQUERDA do titlebar** (fechar, minimizar,
  maximizar) — já rejeitado movê-los para a direita.
- **Cores originais dos botões**: fechar vermelho, minimizar amarelo,
  maximizar verde (círculos 14x14 com hover mais claro).
- Zero mudança em apps: o restyle é só do chrome (lib trixiesell,
  `draw_window_chrome`) — apps desenham só a área de cliente.

## 1. Estado atual (inventariado no código)

| Item | Onde | Estado |
|------|------|--------|
| Sombra | `draw_win_shadow` (lib) | ok (some ao maximizar) |
| Borda 1px | `draw_window_chrome` | azul focado / cinza não focado |
| Titlebar | `draw_window_chrome` | **gradiente azulado 32px + linha acento 0x6AA0FF** (alvo do restyle) |
| Botões | `draw_window_chrome` | círculos coloridos à esquerda, hover ok |
| Título | `draw_window_chrome` | wx+68, wy+8, cor única (focado/não) |
| Arrastar | txserver (`hit_title` 4/5) | ok |
| Duplo clique titlebar | txserver (120ms) | maximiza/restaura — ok |
| Redimensionar | txserver (bordas 6px, shift+clique) | ok |
| Snap | `rs_srv_snap_rect`: 1=metade esq, 2=metade dir, 3=maximizar; arma ao arrastar à borda, aplica ao soltar | ok (sem cantos/quartos) |
| Alt-Tab | txserver (0xA0/0xB0 + 9, `rs_srv_alt_tab_next`) | ok |
| Minimizar | `sys_win_minimize` + ponto pulsante no dock | ok |
| Foco | `sys_win_focus/front`, borda e titlebar distinguem | ok |

## 2. Aparência alvo (Fase 1 — implementada neste commit)

Paleta **neutra escura estilo Win11** (substitui o azulado "terminal"):

| Elemento | Focado | Não focado |
|----------|--------|------------|
| Borda 1px | `0x4B4B55` (cinza sutil) | `0x35353C` |
| Fundo cliente | `0x202026` | `0x1B1B20` |
| Titlebar (flat, sem gradiente) | `0x2A2A31` | `0x232329` |
| Linha separadora titlebar (wy+31) | `0x3A3A44` | `0x2E2E35` |
| Texto do título | `0xF2F5F8` | `0x8A8F98` (Win11 escurece inativo) |

- Titlebar **flat** (Mica): removidos gradiente e a linha de acento
  azul berrante — a distinção focado/não focado vem do brilho da
  titlebar + borda + cor do título.
- Botões, sombra, posições e geometria (32px de titlebar, conteúdo a
  wy+34) **inalterados**.

## 3. Comportamento alvo (tabela completa)

| Interação | Comportamento (Win11) | Status |
|-----------|----------------------|--------|
| Arrastar titlebar | move a janela; perto da borda arma snap | ok |
| Soltar na borda esq/dir | snap metade esquerda/direita | ok |
| Soltar no topo | maximizar (snap_side 3) | ok |
| Soltar num canto | snap quarto de tela (quadrante) | **Fase 2** |
| Duplo clique titlebar | maximiza/restaura | ok |
| Botão fechar | kill + foco para próxima | ok |
| Botão minimizar | minimiza; ponto pulsante no dock; clique no dock restaura | ok |
| Botão maximizar | alterna maximizar/restaura (volta geometria rx/ry/rw/rh) | ok |
| Arrastar borda/canto | redimensiona (margem 6px; shift+clique no interior) | ok |
| Alt-Tab | alterna janelas (reset 400ms) | ok |
| Alt+F4 | fecha a janela focada | **Fase 2** |
| Win + setas | snap (equivalente ao arrastar) | **Fase 2** |
| Clique em qualquer parte | foca a janela (bring-to-front) | ok (hit 4/5 → foco) |

## 4. Viabilidade técnica (renderização por software)

- **Cantos arredondados (assinatura Win11)**: exigem blending/máscara
  da janela sobre o wallpaper — o irongfx hoje não tem alpha por
  janela; `fill_rounded` existe mas o conteúdo do app é um buffer
  retangular commitado por `fx_commit_window`. **Fase 3** (precisa de
  clip arredondado ou composição com máscara no irongfx). Solução
  paliativa proibida: pintar cantos com "cor do wallpaper" (quebra
  com wallpapers variáveis).
- **Animações** (minimizar/maximizar com transição): idem — exigem
  composição de alphas; fora de alcance por ora.
- **Snap de cantos (quartos)**: só lógica (`rs_srv_snap_rect` + armação
  no txserver) — viável na Fase 2.
- **Win+setas / Alt+F4**: teclas já chegam pelo mesmo caminho do
  Alt-Tab — viável na Fase 2.

## 5. Fases

- **Fase 1** (este commit): restyle do chrome na lib (`draw_window_chrome`):
  titlebar flat neutra, bordas sutis, título escurecido quando inativo.
  Zero mudança de geometria/comportamento/botões.
- **Fase 2**: snap de cantos (quartos) + Alt+F4 + Win+setas (lógica
  pura em serverlogic + txserver; hit-tests no shell se necessário).
- **Fase 3**: cantos arredondados e animações — dependem de clip
  arredondado/máscara no irongfx (definir ABI antes).

## 6. Critérios de aceite da Fase 1

1. `cargo build` de trixiesell e txserver sem erros.
2. Boot no QEMU limpo: desktop no ar, janelas abre/arrasta/maximiza/
   minimizar/fecha sem regressão (snap e Alt-Tab continuam ok).
3. Aparência: titlebar flat neutra (sem gradiente/linha azul), janela
   focada mais clara que as inativas, botão à esquerda com cores
   originais preservado.
4. Commit temático em português com o diagnóstico no corpo.
