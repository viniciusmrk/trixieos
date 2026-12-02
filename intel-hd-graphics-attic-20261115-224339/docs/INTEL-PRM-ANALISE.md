# ANÁLISE DO REPOSITÓRIO INTEL-OSGO-GFX-PRM (PRM Intel GPU)
> Repo analisado: `Igalia/intel-osrc-gfx-prm` (944 MB, 170 arquivos, PDFs CC-BY-ND).
> Downloaded em /tmp/opencode/prm/intel-osrc-gfx-prm (análise em
> /tmp/opencode/prm/txt/ via `pdftotext -layout`).
> Este documento registra o que serve para o driver de GPU do TrixieOS.

---

## 1. O que é o repositório

Coleção **oficial dos Programmer's Reference Manuals (PRM) da Intel para
GPUs Gen4–Gen9.5**, extraída de `01.org/linuxgraphics/documentation` e
publicada pela Igalia. Contém o PDF de cada volume de cada geração —
a mesma documentação usada para escrever o `i915` do Linux.

Estrutura por geração:

| Pasta | Geração | iGPU de referência | Máquina-alvo |
|---|---|---|---|
| `000_g35` … `011_kbl` | Gen4 → Gen9.5 | G35, G45, ILK, SNB, IVB, HSW, VVW, BDW, CHV/BSW, SKL, BXT, KBL | Haswell = i3-4005U (005_hsw) · Bay Trail = Celeron N2808 (006_vvw) |

**Nota de licenciamento:** os PDFs são CC-BY-ND — pode-se referenciar
registradores/offsets/campos, mas não copiar textos inteiros. Conteúdo
arquitetural é segredo de projeto — o PRM é a fonte de verdade.

## 2. Mapa para as duas máquinas-alvo

### 2.1 Haswell (i3-4005U, HD Graphics 4400, Gen7.5) — `005_hsw_-_2013/`

| Volume | Páginas | Conteúdo | Uso no driver |
|---|---|---|---|
| vol04 configurations | — | SKU/Device-ID list (SKU GT1/2/3) | validar ID 0x0A16; nada mais |
| **vol12 PCIE Configuration Registers** | 174 | PCI config space + MMIO "uncore" (0x108000+) dos registradores GT | **prioridade 1**: layouts de GGC (0x108040), BDSM (0x1080c0), BGSM (0x108100), TOLUD |
| vol05 memory_views | — | stolen memory, GTT, layout BAR0 | para stolen mem/modo setting |
| vol03 gpu_overview | — | visão geral do Gen7.5 | referência |
| vol11a_display | — | display engine: DPLL, transcoders, pipes, planes | para modesetting |
| vol09/vol10 blitter+… | — | BLT engine (XY_COLOR_BLT, XY_SRC_COPY_BLT) | para 2D aceleração |
| vol02c registers (31k linhas) | — | todos os registradores MMIO do Gen7.5 | consulta local quando CADA reg barre |

### 2.2 ValleyView/Bay Trail (Celeron N2808) — `006_vvw_-_2014/`

| Volume | Páginas | Conteúdo | Uso no driver |
|---|---|---|---|
| **vol11 Graphics Interface** | 71 | **PCI config space completo**: DID 0x00, GTTMMADR 0x10, GMADR 0x18, IOBAR 0x20, GGC 0x50, BDSM 0x5C, MSAC 0x62, BGSM 0x70, MSI 0x90; Memória GTT/stolen; interrupt registers | **prioridade 1** (substitui o vol12 dedicado, inexistente para VVW) |
| vol10 display | — | display engine (DPLL, transcoders, pipes, planes, eDP) | modesetting |
| vol05 memory_views | 109 | stolen memory, GTT table format (32-bit PTE: bits 1:0 valid/snoop, 2:4 reserved, 5:11 GFDT/PD bits, 31:12 page addr) | modesetting framebuffer |
| vol03 gpu_overview | 28 | visão geral do Gen7 LP | referência |
| vol02a–d | — | registradores (enumerations/instructions/commands/structures) | consulta |
| vol04 configurations | 6 | topo de bloco (slices/EUs) | referência de CPU-step |
| vol11 summary já cobre | | PCI + interrupt (IER/IIR/IMR/ISR) | para vsync / IRQ |

**Nota importante:** VVW **não tem** volume dedicado de PCIe config
registers — o equivalente é o **vol11 Graphics Interface**, que
lista DID → BDSM → MSI e todos os registradores do GenLC e GTLC.
O vol15 chv-bsw (Braswell/CherryView) cobre geração 8+, não serve.

## 3. Layout PCI comum às duas GPUs (Device 2, Function 0)

| Offset | Registrador | Tamanho | Função |
|---|---|---|---|
| 0x00 | DID/VID | 32b | 8086:0A16 (Haswell HD 4400) / 8086:0F31 (ValleyView) |
| 0x08 | RIDCC | 8b+24b | revision ID (8b) + class code (0x030000 = VGA) |
| 0x10 | GTTMMADR | 64b | BAR0: 4MB (2MB MMIO + 2MB GTT). GTTADR = BAR0+2MB |
| 0x18 | GMADR | 64b | BAR aperture de 128/256/512MB (128MB default) |
| 0x20 | IOBAR | 32b | janela de MMIO/GTT via I/O (SBIOS only; não usar) |
| **0x50** | **GGC/MGGC0** | 16b | **graphics control: GMS (stolen VRAM size, bits 7:3), GGMS (GTT stolen, bits 9:8)** |
| **0x5C** | **BDSM** | 32b | **base stolen memory (VGA fb + dados; contém o framebuffer da VGA)** |
| 0x62 | MSAC | 8b | aperture size control (128/256/512MB para GMADR) |
| **0x70** | **BGSM** | 32b | **base GTT stolen memory (tabela de tradução física→virtual)** |
| 0x90/0x92/0x94/0x98 | MSI CAP/MC/MA/MD | | MSI (opcional; hoje INTR polling) |
| 0xa8/0x90… | PMCAP/PMCAPID/PMCS | | Power management (não usado) |

### 3.1 Diferença prática Haswell × ValleyView

| Funcionalidade | Haswell (005_hsw) | ValleyView (006_vvw) |
|---|---|---|
| PCI config registers | **vol12 vol12_*-pcie-config-registers.pdf** (dedicated) + MMIO twins em 0x108040+ | **vol11 Graphics Interface** (PCI + GenLC/GTLC num só doc) |
| GGC (modo VGA/GTT stolen) | PCI 0x50 para existência + MMIO 0x108040 | PCI 0x50 apenas |
| BDSM (base stolen mem) | PCI 0x5C + MMIO 0x1080c0 + 0x1080e0 | PCI 0x5C apenas |
| BGSM (GTT stolen) | MMIO 0x108100 | PCI 0x70 |
| DID | 8086:0A16 esperado (i3-4005U HD Graphics 4400) | 8086:0F31 (Celeron N2808) |

## 4. Stolen memory & GTT — uso imediato

Para o driver GPU (i3, primeiro):

1. Ler **PCI 0x50 (GGC)** → GMS (bits 7:3): tamanho da stolen
   memória da GPU (32..512MB). 0=disabled.
2. Ler **PCI 0x5C (BDSM)** → **endereço físico** da stolen memory.
   É onde o BIOS colocou o framebuffer da VGA e estruturas GPU.
3. Ler **PCI 0x70 (BGSM)** → base da GTT stolen memory.
4. Ler **BAR0 (PCI 0x10)** — MMIO da GPU (GTTMMADR): 2MB de MMIO
   + 2MB de GTTADR (só leitura de tabela de tradução).
5. Ler **BAR2 (PCI 0x18)** — aperture de ±128MB para acessar texturas
   via GTT (se precisarmos de modesetting direto).

Para o modesetting, a stolen memory e a tabela GTT são **sempre** o
final: é o que o BIOS deixa alocado e o GTT mapeia. Sem leitura dessas
três BARs + GGC, nada de modesetting.

## 5. O que **não** existe no repositório (gaps)

- Não existe vol12/vol13 para VVW com **PCIe config registers** —
  o conteúdo está no vol11 (reorganizado: "Graphics Interface" =
  PCI regs + MMIO list).
- Não existe documentação de **VBT (Video BIOS Table)** no repositório.
  (VOL10 display diz que o BIOS passa o timing do painel por algum
  meio, mas o formato do VBT não é publicado aqui). Para o eDP nativo
  do Celeron, o VBT seria necessário para modesetting completo.
- **Nenhum volume** inclui** briefing de Linux i915** — exigem todo
  o mapeamento register-by-register à mão.

## 6. Plano de uso

**i3-4005U (Haswell, primeiro):**

1. Usar BAR0 para o MMIO — nosso driver `intel_gfx.c` já lê BAR0 como
   `GTTMMADR` ✓ (endereço correto: MMIO = BAR0+0 a +2MB; GTT só leitura).
2. **Ler PCI 0x50 (GGC)** em `igpu_iniciar` e logar: GMS bits 7:3
   (stolen VRAM size) + GGMS bits 9:8 (GTT stolen size).
3. **Ler PCI 0x5C (BDSM)** e logar: endereço físico da stolen memory
   (framebuffer/GPU data).
4. **Ler PCI 0x70 (BGSM)** e logar: GTT stolen base.
5. Usar `vol02c` (registradores de command stream: BCS, PPR, GMD, etc.)
   para corrigir o ring Blitter — ler os registradores usando BAR0+
   offset digitado do PRM, nunca offsets "chutados" — e comparar
   contra o self-test (igpu_blt=0 hoje).
6. Para modesetting depois: `vol11a_display.pdf` para DPLL/transcoder/
   plane; `vol05` para stolen memory + fence registers.

**Celeron N2808 (Bay Trail, segundo):**

1. PCI 0x5C / 0x70 / 0x50 igual.
2. BAR0 igual (GTTMMADR).
3. Sem VBT no repositório — modesetting exigirá o eDP nativo via
   parâmetros fixos conhecidos (touch de painel 1366×768 se sábio).
4. `vol10` display para DPLL/PLL/timing — com VBT data manual
   derivada (risco alto).

## 7. Resumo para o driver `intel_gfx.c`

- BAR0 (GTTMMADR): é 4MB, mas nosso driver usa só a porção MMIO
  (primeiros 2MB). O PRM diz que BAR0+0x200000 = GTTADR — leitura de
  PTEs. Se o self-test do Blitter falhar por falta de tradução do
  stolen memory, a GTTADR é o lugar de verificar se o stolen memory
  está mapeado antes de mandar a BLT funcionar.
- PCI config space Device 2 Function 0 (mesma porta 0xCF8/0xCFC que
  o kernel usa por padrão) — dá para ler GGC/BDSM/BGSM sem trocar de
  mecanismo de acesso (nem ECAM, nem I/OBAR).
- O GUC/GMD read (0x51000 no BAR0) é documentado em vol02c registers
  — mas o offset não está em nenhum PRM: confirmamos pela convenção
  Intel de 0x51000 (MSG_FUSE). Ler vol02c confirma registro por offset.

## 8. Comando para usar o repositório na pesquisa

```
pdftotext -layout 005_hsw_-_2013/vol12_*.pdf /tmp/opencode/prm/txt/hsw_pcie.txt
pdfgrep -f "XY_COLOR_BLT" 006_vvw_-_2014/*.pdf
```

Avisar: os PDFs são CC-BY-ND — não colar textos inteiros em código
(regra de "in-license"). Offsets e nomes de registradores são fatos
(não protegidos); descrições longas do PRM devem apenas ser
referenciadas.
