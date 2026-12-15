# IronGFX 1.1 — preparacao para 3D (RCS)

Objetivo: evoluir a ABI 2D (1.0, BCS) para uma ABI com abstracoes de
submissao/fence/formato compativeis com um backend 3D futuro (ring
RCS da iGPU), **sem quebrar** apps/servidor atuais (1.0 continua
funcionando; 1.1 e aditivo).

## O que a 1.0 ja tem (base)

- Superficies mapeadas por handle com dono validado (modelo
  `drm_file`): janela (81), desktop (88/89), arbitraria (92/93).
- Damage double-buffered pending->current (modelo `wl_surface`).
- Batch BCS interno ao kernel (`irongfx_begin/emit_copy/end_fence`)
  com fence-sentinela e pipeline de 1 frame no present.
- `fx_caps` local a lib (estimado, nao consultado ao kernel).

## Lacunas para 3D

1. Nao ha **fila de submissao** nomeada: tudo e sincrono/implicito
   (copy) ou interno (present). Um backend 3D precisa de "queue"
   por engine (BCS hoje, RCS amanha) — modelo Vulkan/EGL.
2. Fence e **interna** (`irongfx_wait_fence` so no kernel): cliente
   nao consegue esperar a conclusao de um submit sem polling/present.
3. **Caps nao-versionado**: cliente nao distingue "sem GPU" de
   "engine nao suportada", nem anuncia engines futuras.
4. Superficie sem **formato explicito** (bpp inferido do fb): um
   render target 3D/depth precisa de formato declarado na criacao.

## Desenho 1.1 (aditivo)

### Caps versionado — syscall 94 `fx_caps_query(out*)`
`fx_caps2_t { abi_major=1, abi_minor=1, engines, max_queues,
max_surf_w/h, formats }`. `engines`: bit0=BCS (ring do blitter),
bit1=RCS (reservado; 0 ate o backend 3D existir). Kernel preenche a
partir de `irongfx_ready()`; lib cai para estimativa 1.0 se a
syscall falhar (kernel antigo).

### Fila de submissao — syscalls 95..98
- 95 `fx_queue_create(engine, out_handle)`: engine 0=BCS,
  1=RCS. Handle com geracao+dono (padrao `fx_ctx`/`fx_surf`).
  RCS hoje: cria mas `engines` nao anuncia o bit — submit devolve
  `FX_ERR_NOTSUP` ate o backend existir. Criar fila de engine
  inexistente devolve `FX_ERR_GPU` na hora (caps e a fonte).
- 96 `fx_queue_destroy(handle)`.
- 97 `fx_queue_submit(handle, fx_submit_t*)`: submissao assincrona
  (modelo GL/Vulkan): valida TODAS as ops, depois
  `irongfx_begin` + emits + `irongfx_end_fence`; devolve a fence
  em `fx_submit_t.fence_out` e retorna ja (quem espera e o cliente
  via 98, ou o present seguinte na pipeline 1.0).
  `fx_submit_t { uint32_t version=1; fx_op_t *ops; uint32_t nops;
  uint64_t cmdbuf; uint32_t cmdlen; uint32_t fence_out; }` —
  `cmdbuf/cmdlen` reservados p/ RCS (backend 3D futuro consome
  command buffer cru; BCS os ignora e rejeita cmdlen!=0 por ora).
- 98 `fx_fence_wait(handle, seq, timeout_ms)`: espera dormindo
  (`sched_sleep_ms` em loop, sem spin sob cli) ate a sentinela da
  seq aparecer; timeout 0 = poll. Requer exportar
  `irongfx_fence_done(seq)` (clflush + compara mailbox) no igpu.

### Ops validadas (presente)
`fx_op_t { uint32_t op; int32_t dst_tid, dx, dy; int32_t src_tid,
sx, sy, w, h; uint32_t color; }` — mesma semantica do
`fx_copy_gpu` (84) resolvida por handle/tid (`-2`=backbuffer,
`0`=propria) + `op=2 FILL` (`irongfx_emit_fill`, novo no caminho
 de submissao). Opcodes 3+ reservados (draw) — submit com op
desconhecida falha atomicamente (`FX_ERR_INVAL`, nada emitido).

### Formato de superficie — syscall 99 `fx_surface_create2(desc*)`
`fx_surf_desc_t { w, h, format, flags, out fx_info }`:
`FX_FMT_ARGB8888=1`, `FX_FMT_RGB888=2`, `FX_FMT_DEPTH24=3`
(reservado: aloca memoria+GGTT como as demais; uso pelo BCS e
nulo ate o RCS). `fx_surface_create` (92) continua e mapeia para
o formato do fb. `fx_surface_t` ganha campo `format`.

### Erros novos
`FX_ERR_NOTSUP (-5)`: engine/op/formato nao suportados nesta
build/HW. `FX_ERR_GPU` segue p/ "engine existe, falhou/indisponivel".

## Kernel (synthese de implementacao)

- `igpu.c`: exportar `irongfx_fence_done(seq)` (reusa o mailbox da
  sentinela; telemetria busy ja existe pos-1.0).
- `syscall.c`: tabelas `fx_queues[8]` (dono, engine, gen) no padrao
  de `fx_surfs`; resolve superificies como o caso 84; submit sob
  `basicgfx_lock()` reutilizando `irongfx_begin/emit_*/end_fence`;
  clflush das origens (padrao 84). Nenhuma espera sob lock: wait
  (98) dorme fora de qualquer lock.
- `libirongfx`: `fx_queue_create/destroy/submit/fence_wait`,
  `fx_surface_create2/format`, `fx_caps` v2 via syscall 94 com
  fallback 1.0. `fx_copy_gpu` (84) permanece como atalho sincrono.

## Uso/futuro

- Servidor pode migrar o blit de janelas p/ submit unico por frame
  (ops de todas as janelas + fence; present ja consome a pipeline).
  Nao e pre-requisito do 1.1.
- Backend 3D (RCS): nova engine na mesma fila — `cmdbuf` cru de
  comandos 3D validados por faixa de enderecos (superficies por
  handle) + mesma fence de conclusao. Nenhuma mudanca de API.
- Validacao: QEMU (fallback gracioso: engines=0, submit=NOTSUP/
  GPU) + boot smoke; HW Haswell (BCS submit 1x1 + fence_wait no
  startup do servidor como probe logado).
