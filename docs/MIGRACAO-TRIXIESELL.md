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
  processo do shell. Já decide (fases 2–4, ver "Fases"): scan do dock,
  hit-tests de clique (menu Iniciar, dock, botões de janela, foco em
  clique interior/título) e topbar de volume (`CMD_TOPBAR_HINT`).
  Ainda no compositor (fases finais): Alt-Tab, autostart, hover e
  rendering próprio. launch/kill/focus/move/resize usam as syscalls de
  gestão de janela não-gateadas (43/47/60/62–66).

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

Gating: 130/132/135 exigem `current == SHELL_TID`; 131/133/134 exigem
`current == GFX_SERVER_TID`; 129 só exige tid real (>0) e o chamador
**vira** o shell (ver "Notas de segurança"). Retorno `u64::MAX` (-1)
viola gating.

### Tipos de mensagem (fase 1)

| Valor | Direção | Tipo | Args |
|-------|---------|------|------|
| 1 | shell→comp | `CMD_HEARTBEAT` | a1=ticks |
| 1 | comp→shell | `EV_HELLO` | — (handshake de vuelta) |

### Tipos de mensagem — implementados (fases 2–4)

| Valor | Direção | Tipo | Args |
|-------|---------|------|------|
| 2 | shell→comp | `CMD_DOCK_SET` | a1=seq, a2=n_apps; lista via blob (132) |
| 3 | shell→comp | `CMD_MENU` | a1: 0=fechar, 1=abrir menu iniciar |
| 4 | shell→comp | `CMD_TOPBAR_HINT` | a1: 0=fecha menu volume, 1=abre (e fecha o iniciar), 2=define volume (a2=0..100), 3=toggle mudo, 4=próxima saída de áudio. O compositor executa e propaga ao audio core (136 set vol / 138 set mute / 140 set device; lê 137/139/141/142). Relógio e ícone de rede da topbar **não** passam por aqui: o compositor os desenha do estado local |
| 5 | shell→comp | `CMD_WIN_HINT` | a1=tid, a2: 1=fechar 2=min 3=max 4=foco (foco também p/ clique interior/título). act=5 (fullscreen toggle) existe no executor do compositor; o shell ainda não envia |
| 6 | shell→comp | `CMD_LAUNCH` | a1=índice do app no dock (DYN) |
| 7 | shell→comp | `CMD_LAUNCHED` | a1=idx+1 do autostart (índice da entrada recém-lançada pelo shell via syscall 47, mais 1 = prefixo concluído); o compositor avança `AUTOSTART_IDX` (se `a1` for maior, mantendo o fallback sincronizado sem relançar) e força poll/foco da janela mais nova |
| 9 | comp→shell | `EV_DOCK_CMD` | dock.cfg mudou (Configuracoes) → shell varre o dock sob demanda |
| 11 | comp→shell | `EV_INPUT` | a1=ty, a2=key, a3=mx, a4=my, a5=mb (input espelhado; só com shell delegado) |
| 12 | comp→shell | `EV_WINS` | a1=nwin, a2=focused_tid — só quando nwin ou foco mudam (gate: delegado) |
| 13 | comp→shell | `EV_TICK` | a1=sys_ticks() (10ms) — ~1 Hz (gate: delegado) |
| 14 | comp→shell | `EV_AUTOSTART` | a1=índice do autostart já lançado pelo fallback do compositor (`AUTOSTART_IDX`, ou 0 se o cfg ainda não foi carregado); enviado ao aceitar `CMD_DOCK_SET` (handoff da etapa 4.3) para o shell continuar a partir desse índice sem duplicar |

EV_WINS/EV_TICK: o shell coleta (`SHELL_NWINS`/`SHELL_FOCUSED_TID`/
`SHELL_LAST_TICK`) mas ainda não renderiza nada com eles (etapa 4.2 —
ver "Lacunas conhecidas").

### Tipos planejados (fases futuras)

| Valor | Direção | Tipo | Args (rascunho) |
|-------|---------|------|-----------------|
| 8 | shell→comp | `CMD_LOG` | texto packed (debug) — apenas rascunho, sem uso no código; renumerado de 7 para 8 (valor livre, já que 9/11/12/13/14 são eventos) porque `CMD_LAUNCHED` tomou o valor 7 |

## Fases

- [x] **Fase 0** — Renomeação: `servidor-grafico`→`txserver`, lib
  `trixiesell` extraída (desenho puro), paths `/system/txserver/`.
- [x] **Fase 1** — Fundação IPC: syscalls 129–135, launcher do shell no
  kernel, binário TrixieSell (registro + heartbeat + handshake),
  TXServer consome heartbeat e ecoa `EV_HELLO`. Zero mudança visual.
- [x] **Fase 2** — Shell assume o **scan do dock** (VFS + manifests):
  publica blob + `CMD_DOCK_SET`; servidor desenha do estado recebido.
  O fallback interno do servidor foi **removido** (decisão do usuário):
  o desktop sobe **só com o TrixieSell**. O watchdog de mudez (10s sem
  heartbeat) é **log-only** (não rescaneia) e limpa `SHELL_DELEGATED`:
  o compositor retoma os cliques locais até o shell voltar. O
  `scan_dock` do txserver ficou como **código morto** (removido na
  etapa 4.4). Varredura do dock é **event-driven** (startup +
  `EV_DOCK_CMD` do Configuracoes) — sem polling consumindo recursos.
- [x] **Fase 3** — Input espelhado (`EV_INPUT`): o compositor repassa
  mouse/tecla; o shell faz **hit-tests** (funções puras copiadas para
  o bin do shell — ver "Lições") e decide: menu iniciar (`CMD_MENU`),
  dock (`CMD_LAUNCH`), botões de janela (`CMD_WIN_HINT`: 1=fechar,
  2=min, 3=max, 4=foco — foco também em clique interior/título) e,
  Fase 3+, a topbar de volume (`CMD_TOPBAR_HINT`). O compositor
  **executa** (estado de janelas/foco permanece nele, sem estado
  stale). Com o shell delegado, os ramos locais do compositor (item do
  menu Iniciar com launch/reboot, dock, fechar/min/max, foco
  interior/título) ficam gated por `!SHELL_DELEGATED` — sem delegação
  (shell mudo/morto) o compositor decide sozinho; duplo-clique
  maximize/restore no título, drag/resize/teclado/Alt-Tab seguem
  sempre locais. Reboot/shutdown (40/41) o shell chama direto
  (não-gateadas). Válido: cursor movendo, apps abrindo pelo dock,
  fechar por botão, menu abrir e Desligar por item.
- [ ] **Fase 4** (parcial) — Shell assume **autostart** e decisões de
  menu; cutover; remoção da lógica interna do servidor.
  - [x] 4.1 — Compositor emite `EV_WINS`/`EV_TICK` ao shell (gated por
    `SHELL_DELEGATED`; EV_WINS só em mudança de nwin/foco, EV_TICK ~1 Hz).
  - [x] 4.2 — Shell consome `EV_WINS`/`EV_TICK` (estado coletado, sem
    rendering próprio ainda).
  - [x] R1 — item do menu Iniciar: clique local gated por
    `!SHELL_DELEGATED` (antes podia duplicar launch/reboot do shell).
  - [x] D10 — foco local de clique interior/título gated por
    `!SHELL_DELEGATED` (antes duplicava o `CMD_WIN_HINT(act=4)` do
    shell; duplo-clique maximize e `handled` preservados).
  - [ ] 4.3 (**parcial-concluída**) — Autostart no shell com **handoff +
    fallback**: o compositor entrega `EV_AUTOSTART` (índice já lançado
    pelo fallback) ao aceitar `CMD_DOCK_SET` e só dispara o fallback
    local enquanto `!SHELL_DELEGATED`; o shell continua a partir desse
    índice via syscall 47 e devolve `CMD_LAUNCHED` (a1=idx+1) para o
    compositor avançar `AUTOSTART_IDX` e focar a janela nova sem
    duplicar. Parcial porque, em config curta, o fallback do compositor
    lança a maioria (ou a totalidade) dos apps antes do shell subir e
    assumir (~5s), exercitando o caminho do shell só no restante.
  - [ ] 4.4 (**em andamento**) — Limpeza pós-cutover e dívida técnica:
    removidos do txserver `scan_dock` (morto desde a fase 2),
    `DOCK_DEFAULT`, buffers `SCAN_*` e comentários obsoletos que ainda
    descreviam o scan interno como fallback. **Resíduo aberto**:
    geometria de volume duplicada no bin do shell (`VOL_ICON_DX`,
    `VOL_MENU_DX`, `VOL_MENU_W`, `VOL_MENU_H`, `VOL_SLIDER_W` em
    `trixiesell/src/main.rs` espelhando as constantes públicas da lib),
    paridade de constantes entre compositor/shell/serverlogic (layout
    `TOPBAR_H`/`DOCK_H`/`SLOT_W` e tipos `CMD_*`/`EV_*` declarados em
    mais de um arquivo e mantidos iguais só por convenção/comentário,
    sem fonte única compartilhada) e parser do `autostart.cfg` duplicado
    no shell (~170 linhas, dívida herdada da 4.3). Demais lacunas de
    cutover em "Lacunas conhecidas".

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
  `hit_dock_geom`, `hit_menu_item`). A geometria do menu de volume
  (`VOL_ICON_DX`/`VOL_MENU_DX`/`VOL_MENU_W`/`VOL_MENU_H`/
  `VOL_SLIDER_W`) é também cópia local — espelha as constantes públicas
  da lib (`draw_volume_icon`/`draw_volume_menu`); manter sincronizada.
- **Grace period de input**: o shell descarta EV_INPUT nos primeiros 5s
  após o registro (`REG_TICK`/`INPUT_GRACE_TICKS`) — eventos espúrios de
  boot não disparam hit-tests. Interação conhecido-problemática com a
  delegação (janela morta ~5s — ver "Lacunas conhecidas").

## Lacunas conhecidas (auditoria DWM, pré-cutover)

Achados da auditoria doc×código ainda **abertos** (os fixes R1/D10 já
entraram — ver Fase 4; R2/R4 resolvidos abaixo, com commits):

- **Janela morta ~5s (grace × delegado)** — RESOLVIDA (R2, commit
  `9816d12`): o shell agora liga `INPUT_READY` imediatamente após o
  `CMD_DOCK_SET` (fim do grace), então o intervalo de startup em que os
  cliques não eram decididos por ninguém (ramo local gated + shell
  descartando EV_INPUT) deixou de existir.
- **Overflow de EV_INPUT sem log** — RESOLVIDA (R4, commit `39aedb2`):
  `shell_push_ev` no txserver conta todas as falhas do anel (ret -1) e
  loga com throttle (~1 linha a cada 500 ticks; a 1ª falha sai na hora).
- **EV_WINS/EV_TICK sem consumo visual**: estado coletado no shell mas
  sem rendering próprio (etapa 4.2 "vazia funcionalmente" — topbar/
  dock/relogio seguem desenhados no compositor).
- **`CMD_WIN_HINT` act=5** (fullscreen toggle): executor pronto no
  compositor; o shell ainda não envia.

## Notas de segurança/confiança

- Userspace do TrixieOS é todo de confiança (mesmo modelo de `launch_gui`
  e syscalls de janela não-gateadas). `shell_register` não autentica
  além de "processo real" — qualquer app pode tentar virar shell e
  sobrescrever `SHELL_TID`; aceito nesta fase, anotar se endurecer.
- Anéis: produtor/consumidor únicos, sem lock; overflow descarta com
  -1 (no anel de cmd o shell reenvia heartbeat no ciclo seguinte; no
  de eventos a perda é silenciosa — ver "Lacunas conhecidas").
- Blob: último escritor vence; consumidor copia com `min(len, max)`.