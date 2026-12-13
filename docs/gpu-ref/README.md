# Referência da GPU Intel neste Linux (host)

Dumps somente-leitura do driver `i915` (kernel 6.12.117, Debian 13)
na **mesma máquina/GPU** do HW de teste do TrixieOS
(Haswell-ULT HD 4400, `8086:0A16`, subsistema Lenovo `17aa:3978`).
Coletados via `/sys/kernel/debug/dri/0/` + `dmesg`, 13/dez/2026.

Uso: valores de referência para o driver Rust
(`kernel/rust/igpu/`). Linhas-chave já extraídas nos comentários
do código; estes arquivos são a fonte bruta.

## Arquivos

| Arquivo | Conteúdo | Relevância |
|---|---|---|
| `capabilities.txt` | platform/features (Gen7, GT2, 20 EU, PPGTT 31b, RC6/RPS on) | mapa de features |
| `gpu_info.txt` | estado vivo (IER, FORCEWAKE, fences, RPM) | snapshot de registradores |
| `engine_info.txt` | RCS0/BCS0/VCS0/VECS0: ring MMIO, HEAD/TAIL/CTL, HWSP | base do fence HWSP e do futuro RCS |
| `freq_info.txt` | RPS: RP0 950 / RPe 450 / RPn 200 MHz, RPNSWREQ, thresholds | implementar pedidos de frequência |
| `display_info.txt` | pipe A 1366×768@60 (HTOT 1592 × VTOT 800), timings exatos | modeset futuro |
| `framebuffer.txt` | FBs ativos (pitch 5632 no Xorg / 5504 GOP) | layout de scanout |
| `power_domain.txt` | use-count por domínio (DISPLAY_CORE, PIPE_A, EDP ligados) | refcount de power wells |
| `cdclk.txt` | CDCLK 450 MHz | relógio de display |
| `module-params.txt` | rc6=Y, hangcheck=yes, disable_power_well=1, fbc=0, guc=0 | defaults de referência |
| `runtime_pm.txt` | RPM enabled, D0, usage 11 | runtime PM |
| `dmesg-i915.txt` | boot do i915 (HASWELL/ULT 0a16) | — |
| `error.txt` | "No error state collected" (GPU saudável) | hangcheck nunca disparou |
| `vbt.bin` | VBT (Video BIOS Table) extraída do debugfs | modeset futuro (parser) |

## Notas para o driver

- `disable_power_well=1`: o i915 mantém os power wells de display
  ligados no HSW — valida manter o GLOBAL ligado no TrixieOS.
- HWSP em `engine_info.txt`: seqno em `[0x100]`, mecanismo alternativo
  de fence via `BLT_HWS_PGA (0x4280)` se o `MI_STORE` QWORD falhar.
- Timings do modo: `1366 1434 1479 1592 / 768 772 779 800`, clock
  76,4 MHz, bpp 18 com dither, sem scaler.
