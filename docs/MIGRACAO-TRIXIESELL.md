# Migração TrixieSell — shell do desktop em processo próprio

Modelo estilo Wayland: **TXServer** é o compositor (dono da tela) e
**TrixieSell** é o shell (decisões de UI). Este documento descreve a
arquitetura, o protocolo de IPC e as fases da migração.

## Estado da arquitetura

```
┌────────────────────────── kernel (kbase) ──────────────────────────┐
│  framebuffer/backbuffer, BCS blit, janelas (winbuf), syscalls      │
│  GFX_SERVER_TID: dono da tela (88 map / 89 present / 106 flip)     │
│  SHELL_TID: dono das decisoes de UI (129 registro)                 │
│  anel cmd (shell->comp) 64x6xi32 + anel ev (comp->shell) + blob 8K │
└─────────────────────────────────────────────────────────────────────┘
        ▲                                ▲
        │ syscalls 131/133/134           │ syscalls 129/130/132/135
┌───────┴────────┐              ┌────────┴─────────┐
│   TXServer     │   anéis no   │   TrixieSell     │
│   (compositor) │   kernel     │   (shell)        │
│  desenha tudo: │◄────────────►│  decide tudo:    │
│  trixiesell lib│              │  dock, menu,     │
│  topbar, dock, │              │  topbar, hover,  │
│  janelas, menu │              │  launch, focus   │
└────────────────┘              └──────────────────┘
```

- **TXServer** (`user/rust/txserver`, binário `/system/txserver/bin/txserver`):
  compositor fino — loop de eventos, composição (wallpaper, topbar, dock,
  decoração de janelas, menu), damage tracking, present. O desenho visual
  vem da lib **trixiesell** (`user/rust/trixiesell` rlib) — funções puras
  de desenho parametrizadas (sem syscalls na lib).
- **TrixieSell** (`user/rust/trixiesell`, binário `/system/trixiesell/bin/trixiesell`):
  processo do shell. Nas fases finais toma as decisões: scan do dock,
  hit-tests (hover/clique em dock, topbar, menu, botões de janela),
  Alt-Tab, autostart, launch/kill/focus/move/resize (syscalls de gestão
  de janela já são não-gateadas: 43/47/60/62–66).

## Por que IPC e não dois processos desenhando

- A tela (desktop map/present, syscalls 88/89/106) é **gateada ao
  GFX_SERVER_TID** — apenas um processo desenha pixels. Mantém o modelo
  Wayland (compositor dono do output).
- O input da syscall 16 usa contadores globais (`SEEN_USB`/`SEEN_PS2`):
  se os dois processos fizerem poll, um "rouba" o evento do outro.
  Então o **TXServer permanece o único consumidor de input bruto** e
  espelha eventos ao shell pelo anel de eventos (134).
- Comandos pequenos cabem em registradores (6×i32); dados grandes
  (lista do dock com caminhos/ícones) vão pelo **blob** (132/133).

## Protocolo (syscalls 129–135)

Mensagem = 6×i32: `[0]=tipo, [1..6]=argumentos`. Anéis SPSC sem lock
(64 slots, publish Release / consumo Acquire, wraparound máscara 63).

| # | Nome | Quem chama | Semântica |
|---|------|-----------|-----------|
| 129 | `shell_register()` | shell | registra `SHELL_TID = current tid`; log único no boot |
| 130 | `shell_send(ty, a1..a5)` | shell | empilha cmd no anel; acorda o compositor |
| 131 | `shell_recv(out[6])` | compositor | desempilha 1 cmd; 1=pegou, 0=vazio |
| 132 | `shell_set_blob(src, len)` | shell | publica blob (≤8192 B) |
| 133 | `shell_get_blob(dst, max)` | compositor | copia blob; retorna len |
| 134 | `shell_push_ev(ty, a1..a5)` | compositor | empilha ev no anel; acorda o shell |
| 135 | `shell_poll_ev(out[6])` | shell | desempilha 1 ev; 1=pegou, 0=vazio |

Gating: 129/130/132/135 exigem `current == SHELL_TID`; 131/133/134
exigem `current == GFX_SERVER_TID`. Retorno `u64::MAX` (-1) viola gating.

### Tipos de mensagem (fase 1)

| Valor | Direção | Tipo | Args |
|-------|---------|------|------|
| 1 | shell→comp | `CMD_HEARTBEAT` | a1=ticks |
| 1 | comp→shell | `EV_HELLO` | — (handshake de vuelta) |

### Tipos de mensagem — implementados (fases 2–3)

| Valor | Direção | Tipo | Args |
|-------|---------|------|------|
| 2 | shell→comp | `CMD_DOCK_SET` | a1=seq, a2=n_apps; lista via blob (132) |
| 3 | shell→comp | `CMD_MENU` | a1: 0=fechar, 1=abrir menu iniciar |
| 5 | shell→comp | `CMD_WIN_HINT` | a1=tid, a2: 1=fechar 2=min 3=max 4=foco |
| 6 | shell→comp | `CMD_LAUNCH` | a1=índice do app no dock (DYN) |
| 9 | comp→shell | `EV_DOCK_CMD` | dock.cfg mudou (Configuracoes) → shell varre o dock sob demanda |
| 11 | comp→shell | `EV_INPUT` | a1=ty, a2=key, a3=mx, a4=my, a5=mb (input espelhado) |

### Tipos planejados (fases 4+)

| Valor | Direção | Tipo | Args (rascunho) |
|-------|---------|------|-----------------|
| 4 | shell→comp | `CMD_TOPBAR_HINT` | net_online, net_connecting, volume, mute |
| 7 | shell→comp | `CMD_LOG` | texto packed (debug) |
| 12 | comp→shell | `EV_WINS` | nwin, focused_tid, snapshot p/ dots |
| 13 | comp→shell | `EV_TICK` | ticks (relógio do shell) |

## Fases

- [x] **Fase 0** — Renomeação: `servidor-grafico`→`txserver`, lib
  `trixiesell` extraída (desenho puro), paths `/system/txserver/`.
- [x] **Fase 1** — Fundação IPC: syscalls 129–135, launcher do shell no
  kernel, binário TrixieSell (registro + heartbeat + handshake),
  TXServer consome heartbeat e ecoa `EV_HELLO`. Zero mudança visual.
- [x] **Fase 2** — Shell assume o **scan do dock** (VFS + manifests):
  publica blob + `CMD_DOCK_SET`; servidor desenha do estado recebido.
  O fallback interno do servidor foi **removido** (decisão do usuário):
  o desktop sobe **só com o TrixieSell**; watchdog de mudez (10s) é
  log-only. Varredura do dock é **event-driven** (startup +
  `EV_DOCK_CMD` do Configuracoes) — sem polling consumindo recursos.
- [x] **Fase 3** — Input espelhado (`EV_INPUT`): o compositor repassa
  mouse/tecla; o shell faz **hit-tests** (funções puras copiadas para
  o bin do shell — ver "Lições") e decide: menu iniciar (`CMD_MENU`),
  dock (`CMD_LAUNCH`), botões de janela (`CMD_WIN_HINT`: 1=fechar,
  2=min, 3=max, 4=foco) — o compositor **executa** (estado de janelas/
  foco permanece nele, sem estado stale). Reboot/shutdown (40/41) o
  shell chama direto (não-gateadas). Drag/resize/teclado/Alt-Tab
  seguem no compositor (fora do escopo da fase). Válido: cursor
  movendo, apps abrindo pelo dock, fechar por botão, menu abrir e
  Desligar por item.
- [ ] **Fase 4** — Shell assume **autostart** e decisões de menu;
  cutover; remoção da lógica interna do servidor (mantido mínimo de
  fallback p/ robustez no boot).

## Critério de cada fase

1. `make all` + `./scripts/build-disk.sh` sem erros.
2. Boot no QEMU limpo: log serial mostra registro do shell, handshake
   nos dois sentidos, desktop no ar.
3. Saída visual idêntica à fase anterior (dump/serial p/ conferência).
4. Commit atômico por fase.

## Lições de implementação (validadas na fase 3)

- **Link não-PIE é obrigatório**: `user/rust/trixiesell/.cargo/config.toml`
  (`relocation-model=static`). O loader do kernel NÃO aplica relocations;
  com static-PIE as tabelas de ponteiros estáticos corrompem e calls via
  GOT pulam para lixo (#GP `rip=0x02`). O txserver já tinha essa config;
  o trixiesell não — foi a causa dos "dígitos sumindo" e dos restarts.
- **syscall 16 (get_event)**: `timeout!=0` é o caminho CONSOME (marca
  `SEEN_*` e retorna 1 p/ mouse do compositor); `timeout==0` é dreno/peek
  e **não pode** retornar 1 p/ mouse (SEEN não é marcado → spin infinito
  → compositor congela). Contadores de mouse só o `GFX_SERVER_TID`
  consome (app chamando get_event não "rouba" o SEEN).
- **Buffers persistentes em scan**: `scat()` é APPEND; buffer que persiste
  entre scans (static `CUR_ENT`) precisa ser zerado antes de preencher
  (`*e = ZERO_ENT`) — senão o path acumula a cada varredura (app não
  abre + republish forever).
- **Hit-tests no bin do shell**: o `serverlogic` tem `#[panic_handler]`
  próprio (`hlt` — ilegal em ring 3) que conflita com o do shell
  (`duplicate lang item panic_impl`); as 4 funções puras foram copiadas
  para `trixiesell/src/main.rs` (`hit_title`, `hit_dock_slot`,
  `hit_dock_geom`, `hit_menu_item`).
- **Grace period de input**: o shell descarta EV_INPUT nos primeiros 5s
  após o registro (`REG_TICK`/`INPUT_GRACE_TICKS`) — eventos espúrios de
  boot não disparam hit-tests.

## Notas de segurança/confiança

- Userspace do TrixieOS é todo de confiança (mesmo modelo de `launch_gui`
  e syscalls de janela não-gateadas). `shell_register` não autentica
  além de "processo real" — qualquer app pode tentar virar shell e
  sobrescrever `SHELL_TID`; aceito nesta fase, anotar se endurecer.
- Anéis: produtor/consumidor únicos, sem lock; overflow descarta com
  -1 (shell pode reenviar heartbeat no ciclo seguinte).
- Blob: último escritor vence; consumidor copia com `min(len, max)`.