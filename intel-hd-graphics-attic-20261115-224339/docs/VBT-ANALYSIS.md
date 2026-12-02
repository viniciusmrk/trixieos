# VBT — análise forense do painel (Haswell-ULT, este notebook)

Dump bruto: `docs/i915_vbt.bin` (6144 B, `$VBT HASWELL`), decodificado com
`intel_vbt_decode` do pacote `intel-gpu-tools` 2.0-1 (saída completa em
`docs/i915_vbt.decoded.txt`). Layout do arquivo verificado byte a byte
contra o código aberto `drivers/gpu/drm/i915/display/intel_vbt_defs.h`
(linux master) — **nenhum binário Intel foi desmontado**: o driver i915 e o
VBT são material público, e a "engenharia reversa" aqui é leitura de specs/
structs.

## Identidade do painel (painel 2 / LFP1)

| Item | Valor |
|---|---|
| Tipo | eDP interno, conector **DDI A / PHY A**, AUX-A (0x40), DDC pin 3 |
| Resolução nativa | **1366×768 @ 76,42 MHz** (DTD: hsync [1434,1479], htotal 1592; vsync [772,779], vtotal 800; clock 0x1DDA ×10 kHz) |
| FP timing (block 42, painel 2) | 32 B: LVDS reg 0xE1180 = 0x00300300; **PP_ON_DELAYS 0xC7208 = 0x025807D0** (T3 2000ms, T7 10); **PP_OFF_DELAYS 0xC720C = 0x01F407D0**; LVDS reg vale p/ por HW referenciar |
| Cores | **18 bpp** (painel 6 bits/cor; CRTC dithera; o FB é ×32 por linha) |
| DRRS | estático (DPS type bits = 0x0, "static DRRS") |
| PSR (block 9) | presente na tabela (full_link=0 — desligado por padrão) |
| Power seq (eDP block 27) | T1+T3=2000 ms, T8=10, T9=2000 ms, T10=500 ms, T11+T12=5000 ms |
| Fast link (eDP) | **1.62 Gbps, x1**, pre-emphasis 0 dB, vswing 0,4 V |
| Backlight (LFP block 43) | **LED, PWM 200 Hz**, active_low=não, min=0, level=255, inverter PWM; i2c 0x58/0xaa |
| Painel físico | Mfg MS_ (0x7f36), product 3, serial 3, "LFP_PanelName" |

## Layout dos dados (para o parser C)

```
vbt_header @0:  signature[20] | version u16 @0x14 (100 = 1.0) |
                header_size u16 @0x16 (0x30) | vbt_size u16 @0x18 (0x112f) |
                checksum u8 @0x1a (0x3f) | bdb_offset u32 @0x1c (0x30)
bdb_header @0x30: signature[16] "BIOS_DATA_BLOCK " | version u16 @+0x10 (174) |
                header_size u16 @+0x12 (22) | bdb_size u16 @+0x14 (0x10ff)
Blocos: concatenados após bdb+header_size = 0x46.
  cada bloco: {u8 id, u16 size, u8 data[size]}; percorre-se em stride size+3.
  46 blocos, termina exatamente em bdb+bdb_size (0x112f) ✓
```

Offsets do painel 2:
- block 41 (LFP ptrs): triples {u16 off-from-BDB, u8 size} a partir do byte 1;
  painel i -> fp=triple[3i], dvo=triple[3i+1], pnp=triple[3i+2]
  painel 2 -> fp@BDB+0x0b54 (32B), dvo@BDB+0x0b7a (18B), pnp@BDB+0x0b8c
- block 42 (LFP data): fp_timing = {u16 x, u16 y, depois pares reg/val u32};
  dvo = DTD 18 B (clock 10 kHz; H fields packados em nibbles)
- block 27 (eDP): power_seqs[16] {u16 t1_t3,u16 t8,u16 t9,u16 t10,u16 t11_t12} (160 B),
  color_depth u32 @160, fast_link_params[16] (2 B) @164, sdrrs_msa_timing_delay u32 @196,
  edp_s3d u16 @200, edp_t3_optimization u16 @202
- block 40 (LFP options, BDB<=211): panel_type u8 @0, pfit bits u8 @2,
  channel u32 @4, ssc 6 B @8, panel_color_depth u16 @14, dps u32 @16, blt u32 @20
- block 43 (backlight): entry_size u8 @0 (6), entradas {u8 type:2|active_low:1|i2c_pin:3|i2c_speed:2,
  u16 pwm_freq, u8 min, u8 i2c_addr, u8 i2c_cmd}; levels[16] após as 16 entradas

## O que o VBT nos permite (Degrau A — ver i915_vbt.decoded.txt)

1. **Detectar** o painel e saber o modo nativo sem VBIOS Index/BIOS calls.
2. **Validar** que a GOP entregue pelo GRUB (1366x768x32 pitch 5504) é a
   resolução nativa (é — 1366×768 confirmado pelo VBT e pelo efifb).
3. Preparar **DPMS/backlight** (próxima fase): PWM do PCH com 200 Hz; power
   sequencing com T3=2000 ms etc. — tudo parametrizado pelo VBT.
4. **Nunca** depender de modo-set da VBIOS (quebrado nesta máquina — ver
   docs/BOOTLOADER-WIP.md).

## Estado/Limites

- A versão BDB é 174; os offsets acima são válidos para este dump. Para
  BDB >= 212 (panel_type2 existe) o parser assume byte 1 do block 40.
- O i915 moderno lê o VBT via **ACPI OpRegion** primeiro, PCI ROM depois;
  o TrixieOS só tenta o PCI ROM nesta fase. Se a máquina varrer e não achar,
  cai no GOP atual (log "VBT nao encontrada" e segue).
- Power sequencing da eDP **não é tocado** nesta fase: nenhum registrador
  de pipeline/plane/porta é programado. Somente logs.
