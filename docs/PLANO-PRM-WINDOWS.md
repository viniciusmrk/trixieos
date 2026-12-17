# Plano PRM + modelo Windows (miniport/UMD)

Decisão do projeto (16/dez/2026): **todo driver nasce do manual do
hardware (PRM/spec), nunca de port de outro driver.** A internet
corrobora o mesmo comportamento; i915 e projetos como o SaguiOS são
cross-check pontual. O log de boot no HW é o juiz final.

## Arquitetura estilo Windows (WDDM), adaptada

O Windows separa o driver gráfico em duas metades. Mapeamos 1:1:

| Windows (WDDM) | TrixieOS | Papel |
|---|---|---|
| `dxgkrnl` (núcleo gráfico) | kbase (`driver.rs`, `igpu_shim.rs`, syscalls 81–106) | registro de drivers, dispatch, fila de pedidos |
| Display miniport (kernel) | **`igpu .drv`** (miniport) | hardware: GGTT, ring, fence, power — só submete/escalona |
| User-Mode Display Driver | **IronGFX userspace** (lib no servidor gráfico/apps) | API por cima: traduz primitivas em command buffers/shaders |
| DWM (compositor) | servidor-grafico | compõe janelas via IronGFX |
| VidMm (gerente de memóriapace GPU) | alocador GGTT do miniport (+ PMM/VMM do kernel) | dono das páginas GPU, orçamento de alocação futuro |
| GPU scheduler | fila do miniport (BCS hoje; RCS depois) | ordem de submissão user→kernel, fences |

Regra derivada: **kernel = miniport** (hardware, escalonamento,
memória GPU; nada de API pública), **userspace = UMD** (API,
compilação de primitivas em comandos). O IronGFX do kernel
(`kernel/rust/irongfx`) é a fronteira fina entre os dois — como o
thunk do WDDM — e o BasicGfx é executor de raster/fallback dentro
do miniport lógico, nunca API.

## Fonte primária por driver

| Driver | Fonte primária | Estado |
|---|---|---|
| Intel GPU (`igpu`) | PRM Haswell vols. 02b/02c/05/06/07/10/11a/12 (local) | BCS reescrito do PRM; RCS é a F1 |
| AHCI (`ahci`) | Serial ATA AHCI 1.3.1 (spec pública Intel) | auditoria PRM na F4 |
| USB xHCI/EHCI (`usb`) | specs xHCI/EHCI (USB-IF/Intel) | auditoria PRM na F4 |
| VGA virtual (`bochs`) | Bochs VBE DISPI (projeto Bochs) | simples; F4 |
| Teclado/mouse PS/2 | IBM PS/2 device interfaces | F4 |
| PCI (`pci`), ACPI | PCI 3.0 / ACPI spec (UEFI Forum) | base; F4 conforme necessidade |
| PMM/VMM (`kbase`) | Intel SDM vols. 3/4 (paging/PAT) | PAT-WC já segue o SDM |

## Fases

- **F0 — BCS validado no HW** ✅ (builds #1034/#1040, 16/dez/2026):
  reescrita PRM do miniport (PTE DWord vol.05, ring vol.02c, fence
  `MI_FLUSH_DW` vol.02b). Aceite atingido: `blitter BCS OK` +
  `store_flush ok=1` + GPUTEST `engines>0` + desktop no HW.
- **F1 — RCS textured-quad (PRM vol.07 + estruturas vol.02d)**:
  legacy ring RCS, batch buffer seguro via GGTT, shaders **fixos**
  escritos à mão em ISA Gen7.5 (textured quad + alfa blend),
  fence por `MI_FLUSH_DW`. Sem compilador de shader nesta fase.
  Aceite: quad texturizado com blend na tela via RCS + self-test.
  Estado: batch do PRM montado e ring com **append** (submits no
  offset 0 com HEAD==TAIL não executavam — causa-raiz do F1b
  sentinela); exposto como **IronGFX 1.2** (`FX_OP_DRAW_QUAD`,
  engine RCS, submit síncrono — ver `IRONGFX-1.2.md`). Validação
  final no HW pendente (boot com `RCS quad OK` + `rcs12=ok`).
- **F2 — PPGTT mínimo + multi-engine**: page walker do vol.05,
  submission BCS+RCS no miniport com fences por engine.
  Aceite: batch de userspace (seguro) executa via PPGTT.
- **F3 — UMD-lite no IronGFX userspace**: primitivas da API viram
  command buffers montados no servidor gráfico; o miniport só
  escalona e sincroniza (fences). Desktop continua BCS onde der.
  Aceite: mesmo desktop, comandos nascendo no userspace.
- **F4 — Auditoria PRM dos demais drivers**, um por vez, no mesmo
  padrão do igpu: spec citada no código, self-test/diag no log,
  rollback quando houver escrita arriscada (padrão D044/SaguiOS).

## Regras operacionais (herda REGRAS-DE-TRABALHO.md)

- Imagem de HW sempre limpa e nunca bootada; MD5 informado antes.
- QEMU: matar só pelo `build/qemu/qemu.pid` + filho (`pgrep -P`).
- Commits pequenos e temáticos; diagnóstico no corpo da mensagem.
- Toda divergência PRM×HW (ex.: pitch do XY_BLT em bytes) fica
  registrada em comentário no código com a evidência.
- Falha de self-test = fallback limpo (CPU), nunca estado parcial.
