# USB — mapa do driver e auditoria (spec-first)

Driver em `kernel/rust/usb/src/lib.rs` (~4.5k linhas, arquivo único;
nasceu como transcrição 1:1 do antigo `usb.c`, derivado do
comportamento do Linux). Esta auditoria mapeia a estrutura atual e
registra os desvios de spec corrigidos numa versão voltada ao
TrixieOS. Fontes: xHCI 1.2 (Intel), EHCI 2.0, USB 2.0/3.x, HID 1.11
e BOT/MSC; Linux (`drivers/usb/host/xhci*`) só como cross-check.

## Mapa (como o driver é hoje)

```
PCI probe (drv_init)
 ├─ xhci_probe ── cap/op/rt/db, BIOS handoff (xECP), stop+reset+CONFIG
 │    └─ xhci_start: DCBAA, cmd ring, event ring (ERST 1 seg/64 TRBs),
 │       scratchpad, RUN, NOP, scan_ports + enumerate_port por porta
 │         ├─ reset_port (PR+PP, espera PRC, wait ticks)
 │         ├─ EnableSlot -> AddressDevice (EP0 ctx+ring; velocidade do PORTSC)
 │         ├─ EP0: GET_DEVICE_DESCRIPTOR(18) -> CONFIG(9) -> CONFIG(tot)
 │         ├─ parse_config: HID boot (classe 3, prot 1/2) e MSC BOT
 │         ├─ SET_CONFIGURATION + SET_PROTOCOL/HID report descriptor
 │         └─ ConfigureEP (ctx de EP copiado do slotctx) + arm TRBs HID
 ├─ ehci_probe ─ handoff EECP, async list head, probe_seq, enumera portas
 │    (SET_ADDRESS alocado, GET_DESC/CONFIG, HID mouse poll por qTD)
 └─ uhci: só presence (sem driver)

Serviço (thread usb_service_start, poll 1ms sem eventos):
 usb_poll -> ehci_ms_poll (se EHCI mouse), hotplug EHCI (CSC),
 xhci_next_event em loop (event ring sob EVT_LOCK; ERDP=próximo,
 ciclo/ECP), handle_transfer (HID kbd/mouse; cc decide rearm/recover),
 watchdog de endpoint (dequeue esperado == próximo TRB),
 recovery (StopEP/ResetEP/SetTRDeq) c/ teto de 3 re-enumeracoes,
 port_check (PSC) + retry de porta com backoff de 10s na falha.
MSC (xHCI e EHCI): CBW -> data (bulk, chunk 4K/16K) -> CSW (sig/tag/
status conferidos) via rings bulk dedicados.
```

Estado global (a "cara" atual do driver): um slot HID kbd, um mouse,
um MSC; EP0 era **um ring global único** do último device endereçado;
endereços EHCI fixos (5 e 6); esperas por contagem de `pause()`.

## Desvios encontrados e correções (esta versão)

| # | Onde | Spec | Antes | Agora |
|---|---|---|---|---|
| 1 | EP context interval (xHCI) | xHCI §4.8.4: campo é expoente (serviço a cada 2^n·125µs); FS/LS = expoente de `bInterval*8` clamp [3,10], HS/SS = clamp(bInterval,1,16)−1 | `bInterval` cru no campo → mouse FS de 8 ms servido a cada **32 ms** | `rs_usb_xhci_ep_interval(speed, bInterval, int)` com a conversão; velocidade lida do slotctx |
| 2 | EP0 xHCI | cada device tem seu EP0 ring/dequeue/ciclo | ring/idx/ciclo globais do último `AddressDevice`: `ep0_control` de outro slot (ex.: retry de porta A após B enumerar) usava o ring de B | `EP0_*_BY_SLOT[32]` por slot em `address_device`/`ep0_control` |
| 3 | HID mouse (layout) | HID 1.11: formato do report vem do **report descriptor** (boot protocol é o caso especial de 3 bytes) | decode fixo btn/dx/dy int8 (boot) — quebra em eixos 16 bits, report-id, offsets diferentes | parser de short-items (`rs_usb_hid_parse_mouse_desc`) + `rs_usb_ms_decode2` genérico (bits/sinal/report-id); boot só quando o layout parseado é o do boot ou o descriptor não vem — layout divergente usa **report protocol** |
| 4 | TRB de mouse/kbd | o controlador entrega até o `wMaxPacketSize` | comprimento fixo 4/8: report maior que isso = babble/stale | `MS_MPS`/`HID_MPS` do descritor de endpoint (fallback 4/8) |
| 5 | Reset de porta (xHCI) | USB2: reset ≥ 50 ms; PRC sinaliza o fim | poll de PRC com teto de 500k `pause()` (~ms em CPU rápida) + waits de tick | poll com 20M de margem + waits existentes |
| 6 | BOT/MSC (xHCI) | BOT: stall em data/CSW pede clear-halt/reset recovery | falha retornava −1 com o EP haltado para sempre | `msc_bot_recover`: ClearFeature(ENDPOINT_HALT) nos 2 bulk (EP0 do slot) + ResetEP |
| 7 | Esperas EHCI | prazos são de tempo, não iterações | `ehci_wait_qtd` por contagem de pauses (5–200 ms conforme a CPU) | deadline por ticks (~200 ms) |
| 8 | Enumeração EHCI | endereço é recurso do barramento | endereço fixo 5 (probe parava no 1º device; hotplug 5/6) | alocador `ehci_alloc_addr()` + varredura de todas as portas (`EHCI_PORT_DONE`) |

## Deliberadamente mantido (decisões TrixieOS, não defeitos)

- **Polling** em thread de serviço (1 ms) em vez de interrupções
  MSI/MSIX: é o modelo do sistema (mouse PS/2 também é varrido);
  o item 1 acima importa justamente porque o *escalonamento do EP*
  pelo HC continua valendo mesmo com poll de software.
- Um mouse + um teclado + um MSC (singletons): o compositor tem um
  ponteiro; hubs USB não são suportados (portas do root hub sim).
- EHCI só async list (sem periodic list): mouse via poll de qTD
  síncrono — suficiente para o fallback EHCI; o caminho sob
  suporte é o xHCI (Haswell).
- Kbd permanece boot protocol (expansion: layout genérico de
  teclado é trabalho futuro, mesmo arcabouço do item 3).

## Riscos/limitações conhecidos (não mexidos aqui)

- xHCI: sem interrupções no event ring (IMAN/IMOD intactos; ok em
  poll), sem `No-Op` periódico além do inicial, sem suporte a
  hubs nem a grandes transferências >16K por TRB além do chunking.
- `ep0_control` conclui pelo *primeiro* transfer event EP1 do slot
  (funciona pela disciplina de um comando por vez sob os locks).
- EHCI MSC/HID endpoint único: um segundo mouse EHCI não é
  suportado (primeiro a enumerar vence, como no monitor de 1).

## Verificação

- QEMU xhci + usb-mouse/usb-kbd: enumeração e `HID mouse armed`,
  teclado detectado, tela/desktop normais; movimento injetado via
  QMP (`input-send-event`) gera eventos só com o decode correto.
- HW Haswell: boot completo (BCS/RCS inalterados), mouse com
  latência do item 1, `USBPERF`/`USB dbg rec=0` estáveis.
