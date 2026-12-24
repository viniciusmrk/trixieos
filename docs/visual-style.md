# Padrão Visual dos Programas (TrixieOS)

Baseado nos tokens centralizados em `user/rust/ironui/src/theme.rs`
(ainda inspirado no visual dark do Windows 11: superfícies escuras,
cantos arredondados, sem sombras por padrão).

## Paleta (tokens)

| Token (IronUI) | Hex | Uso |
|---|---|---|
| `BG` | `#1E1E2E` | fundo de conteúdo |
| `SURFACE` | `#2A2D3A` | painéis elevados |
| `SURFACE2` | `#232E45` | barras/inputs |
| `WIN_BG` | `#1A1E26` | fundo de janela/lista |
| `SIDEBAR_BG` | `#181B21` | barra lateral |
| `PANEL` | `#232831` | modal/popover principal |
| `PANEL_DARK` | `#20242C` | campo/painel interno |
| `TITLEBAR` | `#2D3440` | barra de título de modal |
| `MENU_BG` | `#2A2F38` | menu de contexto |
| `INPUT_BG` | `#171B22` | entrada de texto |
| `BORDER` | `#3A4A66` | bordas |
| `TEXT` | `#EAF0FA` | texto principal |
| `TEXT_SOFT` | `#DCE3EC` | texto secundário claro |
| `TEXT_DIM` | `#AAB4C2` | texto esmaecido |
| `ACCENT` | `#4DA3FF` | realce (seleção, foco) |
| `HOVER` | `#343B47` | hover de item/botão |
| `OK` / `DANGER` | `#4CAF50` / `#E06C75` | estados |

## Geometria

- **Janelas modais**: tamanho 420×170 (com campo de input) ou 380×200
  (listas, ex.: seletor "Escolher executavel"); cantos arredondados
  (raio 8, `fx_fill_rounded`), borda de 1px, faixa de título de 30px
  (`TITLEBAR`).
- **Linhas de lista**: altura 20; checkbox 14×14; alinhamento:
  checkbox em `(196, y+1)`, título em `(220, y)`, caminho em `(376, y)`.
- **Textos de info/labels** (fora das linhas de lista): também começam em
  `x=220` (mesma coluna do título), para não sobrepor o checkbox.
- **Botões**: `fx_fill_rounded` com raio 5; hover muda a cor
  (ex.: `0x2E7D5A` normal, `0x3A6FB0` no hover).

## Tipografia

- Labels de 8px: `fx_text_scaled(..., scale 1)` (antialiasing via tent).
- Textos pequenos/monos (1px etc.): `fx_text`.

## Sombras

- 5 degraus (offset 10,8,6,4,2), desligadas por padrão
  (`sombra=0` em `/usuario/trixie/.config/gui/theme.cfg`).

## Convenções de posição (seletor e botão)

- Botão "Adicionar caminho" (aba Inicialização): retângulo `(196, ay)`,
  `w=210, h=22`, com `ay = 26 + dock_n*20 + 46`.
- Linhas do seletor: `ry = y0+60 + i*20`; checkbox em `(x0+14, ry+1)`,
  título em `(x0+24, ry)`, caminho em `(x0+180, ry)`.
