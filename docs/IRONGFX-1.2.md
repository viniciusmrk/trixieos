# IronGFX 1.2 — engine RCS + DRAW_QUAD

Aditivo sobre a 1.1 (doc: `IRONGFX-1.1.md`): a mesma fila de
submissão ganha a **engine RCS** (3D da iGPU Haswell), com a op
validada **`FX_OP_DRAW_QUAD`** — o miniport monta o batch 3D do PRM
(vol. 07 + estruturas vol. 02d) a partir dela. Nada muda para
apps 1.0/1.1 (BCS, present, flip, cópia seguem idênticos).

## Caps (syscall 94, `fx_caps2_t`)

- `abi_minor = 2` (o *kernel* implementa a ABI 1.2; engines vazia
  ≠ ABI antiga — sem GPU o bitmask é 0, como na 1.1).
- `engines`: **máscara** — bit0 = BCS, bit1 = RCS (bit setado só com
  o ring RCS do miniport de pé; o Monitor já lia `engines & 2`
  para "Aceleracao 3D").
- `reserved[0]` (flags): bit0 = RCS pronto, bit1 = op DRAW_QUAD.
  Exposto como `FxCaps.reserved[0]` na lib (layout da struct não
  mudou na 1.2).
- `gpu_copy`/`async_submit` da lib seguem o **bit BCS**: o submit
  RCS é síncrono (ver abaixo), não assíncrono com fence.

## Fila RCS (syscalls 95/97)

- 95 `fx_queue_create(engine=1)`: `-5 FX_ERR_NOTSUP` até o ring RCS
  subir no miniport; depois, fila normal (handle geração+dono).
- 97 `fx_queue_submit` numa fila RCS aceita **somente**
  `FX_OP_DRAW_QUAD`; ops cruzadas (COPY/FILL/PRESENT na RCS,
  DRAW_QUAD na BCS) são rejeitadas na validação (`FX_ERR_INVAL`,
  nada executado).
- **Semântica síncrona**: o kernel chama o miniport sob
  `irongfx_lock()`; o submit só retorna quando o ring confirma
  execução completa (PIPE_CONTROL + HEAD==TAIL no ring). Logo
  **`fence_out = 0` = "concluído no retorno"** (o 0 continua
  significando batch vazio na BCS — nos dois casos esperar é
  no-op; `fx_fence_wait` com seq 0 rende ok imediato).
  Limitação conhecida da 1.2: enquanto um DRAW_QUAD executa, o
  lock do IronGFX está tomado (batch único compartilhado no
  miniport). Assincronia/fila real de batches é trabalho futuro
  (F2/F3 do plano).

## Op DRAW_QUAD

`fx_op_t` reusada: `dst_tid/dx/dy` = destino, `src_tid/sx/sy` =
origem na textura, `w/h` = tamanho, `color` ignorado.

- Superfícies **ARGB8888** (4 B/px): pitch múltiplo de 4 e
  `pitch >= 4*w` nas duas (RGB888/DEPTH24 rejeitados até o resolve
  expor o formato). Origem pode ser superfície arbitrária, janela
  própria (`tid 0`) ou backbuffer (`-2`); destino idem.
- Bounds clampados como no COPY (parcialmente fora = clipa;
  vazio = op pulada).
- `fx_fill` CPU na textura é descarregado (clflush por linha,
  mesmo caminho do COPY).
- No destino: marca dirty (`winbuf_mark_dirty`/damage desktop)
  como COPY/FILL. **Não apresenta**: present continua decisão do
  chamador (o helper `fx_draw_quad` documenta o mesmo contrato).

## Lib (`user/rust/irongfx`, espelhada em `user/libirongfx.h`)

- `FX_ENGINE_RCS=1`, `FX_ENGINES_BCS/RCS`, `FX_CAPS_FLAG_*`,
  `FX_OP_DRAW_QUAD=4`.
- `fx_draw_quad(dst, dx, dy, tex, sx, sy, w, h)`: fila RCS criada
  preguiçosamente (padrão `FILL_Q`), submit de 1 op; se um dia o
  RCS virar assíncrono (fence ≠ 0), espera a fence aqui dentro.
- `fx_caps`: `engines` vira a máscara do kernel; `reserved[0]`
  recebe as flags 1.2.

## Miniport (igpu .drv)

- Exports novos na tabela do shim: `rcs_ready` (ring de pé) e
  `rcs_draw_quad(dst…, tex…, dx, dy, sx, sy, w, h)` — batch 3D
  (secure GGTT) via legacy ring RCS, mesmo builder do self-test
  F1b: PIPELINE_SELECT, STATE_BASE_ADDRESS (bases = batch),
  URB + shaders pass-through, SF/WM/SBE, PS kernel fixo de
  amostragem (8 instruções EU Gen7), binding table (RT + textura),
  VERTEX_ELEMENTS/BUFFERS, DRAWING_RECTANGLE do tamanho do RT,
  3DPRIMITIVE RECTLIST.
- **Correção F1b (HEAD)**: submits no ring RCS agora fazem
  **append** na posição corrente do HEAD (helper
  `rcs_ring_reserve`). Forçar TAIL=8 no offset 0 depois do
  self-test deixava HEAD==TAIL e o hardware não executava nada
  (RT sentinela, FAULT=0). Com append, o HW #1077 confirmou:
  batch executado (`HEAD=0x10`) mas sem desenhar.
- **Correção F1b (Dynamic base)**: no `STATE_BASE_ADDRESS`, o
  DW3 (Dynamic State Base, PRM vol.02b) estava zerado/sem MODIFY.
  Sampler, blend, CC viewport e SF_CL são offsets relativos a
  essa base — eram lidos de endereço errado (lixo), então nada
  rasterizava. DW2/DW3/DW5 apontam para o batch (Surface/
  Dynamic/Instruction), como no igt; DW1 zerado como no igt.
  HW #1077 também mostrou o mailbox do self-test zerado
  (`mb=0`, `FAULT=0`) — store RCS segue não pousando, mas o
  batch executa e o submit DRAW_QUAD conclui por HEAD==TAIL.
  Validação final: `RCS quad OK` + `rcs12=ok` no próximo boot.
- **Correção F1b (estado stale + flush)**: HW #1078/#1080
  seguiu sem desenhar (`sub=ok`, destino intocado) com todos
  os valores de packet conferidos contra os headers do igt
  (pitch/MOCS/URB/PS/SF/formats/blend). O igt se apoia no
  null render state que o i915 emite na criação do contexto;
  nós partimos do estado que o GOP/BIOS deixou. Dois gaps
  fechados: (a) `DEPTH_STENCIL_STATE_POINTERS` (0x7825) para
  um DS zerado (depth/stencil OFF, PRM vol.02d) — depth-test
  ligado stale descartaria tudo sem fault; (b) PIPE_CONTROL
  no ring antes do batch (o `flush_render` do igt).
- FF: `cmdbuf` cru de userspace continua **reservado** (F2/F3):
  1.2 valida ops nomeadas, não aceita batch arbitrário.

## Validação

- QEMU/Bochs: `engines=0`, fila RCS → NOTSUP, `rcs12=skip`
  (suite já rende FAIL esperado sem GPU, como na 1.1).
- HW Haswell: boot do miniport (`RCS quad OK`), gputest
  `rcs12=ok` (submit direto + `fx_draw_quad` com sub-retângulo),
  desktop e demais itens inalterados.
