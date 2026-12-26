MANUAL DOS DRIVERS DE ÁUDIO — TrixieOS (High-Definition-Audio.drv e AC'97-universal.drv)

Este documento único contém as especificações dos dois drivers de áudio do TrixieOS: High-Definition-Audio.drv (Intel HDA) e AC'97-universal.drv (AC'97). Os drivers são módulos (.drv) carregados pelo driver manager, com detecção automática via PCI. Ambos expõem a mesma interface de áudio (áudio core) ao userland, sem que o userland saiba qual driver está por baixo. O manual cobre a arquitetura, a detecção PCI, a interface de áudio core, o driver HDA (controlador, CORB/RIRB, codec, widgets, BDL/DMA), o driver AC'97 (controlador, codec, barramentos, DMA) e os critérios de aceite.

## 1. VISÃO GERAL E DECISÃO

O TrixieOS adota dois drivers de áudio, um para cada padrão: High-Definition-Audio.drv (Intel HDA, padrão de 2004 em diante) e AC'97-universal.drv (AC'97, padrão até 2004). Os drivers são módulos (.drv) carregados pelo driver manager, com detecção automática via PCI (class 0x04, subclass 0x01 para AC'97; class 0x04, subclass 0x03 para HDA). Ambos expõem a mesma interface de áudio core ao userland (audio_open, audio_close, audio_set_format, audio_write, audio_set_volume, audio_set_mute). O userland usa o áudio core sem saber qual driver está por baixo. O driver manager faz o match PCI e carrega o driver correto.

Decisão registrada: dois drivers de áudio (High-Definition-Audio.drv e AC'97-universal.drv). Detecção automática via PCI (class 0x04, subclass 0x01 ou 0x03). Ambos expõem a mesma interface de áudio core. O driver manager faz o match PCI e carrega o driver correto. O HDA é implementado primeiro (padrão bem documentado, hda-nostd como referência). O AC'97 é implementado depois, com quirks por controlador (Intel ICH, VIA, ATI, ALi, etc.).

## 2. ARQUITETURA EM CAMADAS

A arquitetura de áudio do TrixieOS é:

┌──────────────────────────────────────────────────┐
│  Userland (apps, terminal, navegador)            │
├──────────────────────────────────────────────────┤
│  Áudio core (API de áudio: audio_open, write...) │
├──────────────────────────────────────────────────┤
│  High-Definition-Audio.drv (Intel HDA)           │
│  AC'97-universal.drv (AC'97)                     │
├──────────────────────────────────────────────────┤
│  Driver manager (match PCI, carrega o .drv)      │
├──────────────────────────────────────────────────┤
│  Kernel (PCI, MMIO, DMA, IRQ)                    │
└──────────────────────────────────────────────────┘

O áudio core fica no kernel (ou num módulo base) e expõe a API de áudio. Os drivers (HDA e AC'97) implementam essa API. O driver manager faz o match PCI e carrega o driver correto. O userland usa o áudio core.

## 3. DETECÇÃO PCI

A detecção é via PCI, olhando a classe do dispositivo:

- AC'97: class 0x04 (multimedia), subclass 0x01 (audio), prog_if 0x00.
- Intel HDA: class 0x04 (multimedia), subclass 0x03 (HDA), prog_if 0x00.

O driver manager faz o match PCI e carrega o driver correto:
- Se class 0x04, subclass 0x01 → carrega AC'97-universal.drv.
- Se class 0x04, subclass 0x03 → carrega High-Definition-Audio.drv.

## 4. INTERFACE DE ÁUDIO CORE

A interface de áudio core é a mesma para ambos os drivers. As funções principais são:

typedef struct {
    u32 sample_rate;    // ex: 44100, 48000
    u8  channels;       // ex: 2 (estéreo)
    u8  bits;           // ex: 16, 24, 32
} audio_format_t;

int  audio_open(audio_format_t *fmt);
int  audio_close(void);
int  audio_set_format(audio_format_t *fmt);
int  audio_write(const void *buffer, u32 size);
int  audio_set_volume(u8 volume);    // 0-100
int  audio_set_mute(bool mute);
int  audio_get_buffer_size(void);
void audio_flush(void);

O userland chama audio_open, audio_write, audio_close. O áudio core repassa para o driver (HDA ou AC'97). O driver faz o DMA e o controle do codec.

## 5. DRIVER HIGH-DEFINITION-AUDIO.DRV (INTEL HDA)

### 5.1 Responsabilidade

O driver HDA implementa o controlador Intel HDA (padrão de 2004 em diante). Ele inicializa o controlador (reset, GCTL, GCAP), configura o CORB/RIRB (os ring buffers de comunicação com o codec), descobre o codec (vendor/device ID, function groups), enumera a árvore de widgets (DACs, ADCs, mixers, seletores, pinos), encontra o caminho de saída (DAC → Mixer → Pino), toca PCM via DMA (BDL — Buffer Descriptor List), e controla volume/mute.

### 5.2 Estruturas

Estruturas do HDA:

hda_controller_t (pci, mmio, corb, rirb, codec, widgets, streams)
hda_codec_t (vendor_id, device_id, function_groups, widgets)
hda_widget_t (node_id, type, capabilities, connections)
hda_stream_t (dma_buffer, bdl, format, running)

### 5.3 Registradores do controlador

Registradores do HDA (offsets a partir do BAR0):

GCAP (0x00): Global Capabilities
GCTL (0x08): Global Control (reset, etc.)
STATESTS (0x0E): State Change Status
INTCTL (0x20): Interrupt Control
INTSTS (0x24): Interrupt Status
CORBLBASE (0x40): CORB Lower Base Address
CORBUBASE (0x44): CORB Upper Base Address
CORBWP (0x48): CORB Write Pointer
CORBRP (0x4A): CORB Read Pointer
RIRBLBASE (0x50): RIRB Lower Base Address
RIRBUBASE (0x54): RIRB Upper Base Address
RIRBWP (0x58): RIRB Write Pointer
RIRBCNT (0x5A): RIRB Response Interrupt Count
SDCTL (0x80 + 0x20 * stream): Stream Descriptor Control
SDSTS (0x83 + 0x20 * stream): Stream Descriptor Status
SDLPIB (0x84 + 0x20 * stream): Stream Descriptor Link Position
SDCBL (0x88 + 0x20 * stream): Stream Descriptor Cyclic Buffer Length
SDLVI (0x8C + 0x20 * stream): Stream Descriptor Last Valid Index
SDFMT (0x92 + 0x20 * stream): Stream Descriptor Format
SDBDPL (0x98 + 0x20 * stream): Stream Descriptor BDL Pointer Lower
SDBDPU (0x9C + 0x20 * stream): Stream Descriptor BDL Pointer Upper

### 5.4 Inicialização do controlador

A sequência de inicialização do HDA é:
1. Mapear o BAR0 via mmio_map.
2. Reset do controlador (GCTL.RST = 1, aguardar RST = 0).
3. Ler GCAP (número de streams, 64-bit, etc.).
4. Alocar o CORB (256 entries × 4 bytes = 1 KiB, alinhado a 128 bytes) e o RIRB (256 entries × 8 bytes = 2 KiB, alinhado a 128 bytes).
5. Configurar CORBLBASE/CORBUBASE e RIRBLBASE/RIRBUBASE.
6. Configurar CORBWP e RIRBWP.
7. Configurar INTCTL (habilitar interrupções).
8. Descobrir o codec (HDA_CMD_GET_VENDOR_ID, HDA_CMD_GET_DEVICE_ID).
9. Enumerar os function groups (HDA_CMD_GET_PARAMETER, param 0x04).
10. Enumerar a árvore de widgets (HDA_CMD_GET_PARAMETER, param 0x04 e 0x0E).
11. Encontrar o caminho de saída (DAC → Mixer → Pino).
12. Configurar o codec (volume, mute, etc.).

### 5.5 Comunicação com o codec (CORB/RIRB)

O CORB (Command Output Ring Buffer) e o RIRB (Response Input Ring Buffer) são os ring buffers de comunicação com o codec. O driver escreve um comando no CORB (4 bytes: codec address + node ID + command + payload), incrementa o CORBWP, e aguarda a resposta no RIRB (8 bytes: response + response tag). O RIRBWP é incrementado pelo hardware quando há resposta. O driver lê a resposta e processa.

### 5.6 Descoberta do codec e widgets

A descoberta do codec usa comandos HDA:
- HDA_CMD_GET_VENDOR_ID (0xF00): vendor ID.
- HDA_CMD_GET_DEVICE_ID (0xF02): device ID.
- HDA_CMD_GET_PARAMETER (0xF00): parâmetros do function group (0x04 = function group type, 0x05 = capabilities).
- HDA_CMD_GET_PARAMETER (0xF00): parâmetros do widget (0x04 = widget capabilities, 0x0E = connections).

A enumeração da árvore de widgets segue as connections (widgets conectados ao widget atual). O driver encontra o caminho de saída (DAC → Mixer → Pino) e configura o codec (volume, mute).

### 5.7 Tocar PCM via DMA (BDL)

O HDA toca PCM via DMA. O driver aloca um buffer de áudio (ex: 48 kHz, 16-bit, estéreo, 4096 bytes), aloca o BDL (Buffer Descriptor List, 16 bytes por entrada: address 64-bit, length 32-bit, flags 32-bit), configura o stream (SDCTL, SDSTS, SDLPIB, SDCBL, SDLVI, SDFMT, SDBDPL, SDBDPU), e habilita o stream (SDCTL.RUN = 1). O hardware faz o DMA do buffer para o codec, que toca o som.

## 6. DRIVER AC'97-UNIVERSAL.DRV (AC'97)

### 6.1 Responsabilidade

O driver AC'97 implementa o controlador AC'97 (padrão até 2004). Ele inicializa o controlador (reset, BAR0/BAR1), configura o codec (volume, mute, taxa de amostragem), e toca PCM via DMA (bus master). O driver é "universal" no sentido de cobrir os controladores AC'97 mais comuns (Intel ICH, VIA, ATI, ALi, etc.), com quirks por controlador.

### 6.2 Estruturas

Estruturas do AC'97:

ac97_controller_t (pci, mmio, codec, streams)
ac97_codec_t (vendor_id, device_id, capabilities)
ac97_stream_t (dma_buffer, format, running)

### 6.3 Registradores do controlador

Registradores do AC'97 (BAR0 = mixer, BAR1 = bus master):

BAR0 (mixer):
- 0x00: Reset
- 0x02: Master Volume
- 0x04: Headphone Volume
- 0x18: PCM Out Volume
- 0x2C: PCM Out Sample Rate
- 0x2E: PCM Out Front DAC Rate
- 0x30: PCM Out Surround DAC Rate
- 0x32: PCM Out LFE DAC Rate
- 0x7C: Vendor ID1
- 0x7E: Vendor ID2

BAR1 (bus master):
- 0x00: PCM Out Buffer Descriptor List Base Address
- 0x04: PCM Out Current Buffer Descriptor
- 0x05: PCM Out Last Valid Buffer Descriptor
- 0x06: PCM Out Status
- 0x08: PCM Out Control
- 0x10: PCM In Buffer Descriptor List Base Address
- 0x14: PCM In Current Buffer Descriptor
- 0x15: PCM In Last Valid Buffer Descriptor
- 0x16: PCM In Status
- 0x18: PCM In Control

### 6.4 Inicialização do controlador

A sequência de inicialização do AC'97 é:
1. Mapear o BAR0 (mixer) e o BAR1 (bus master) via mmio_map.
2. Reset do controlador (escrever 0 no registrador de reset do BAR0).
3. Ler o Vendor ID1 e Vendor ID2 (BAR0 0x7C, 0x7E).
4. Configurar o codec (volume, mute, taxa de amostragem).
5. Alocar o BDL (Buffer Descriptor List, 8 bytes por entrada: address 32-bit, length 16-bit, flags 16-bit).
6. Configurar o BAR1 (BDL base, LVI, status, control).
7. Habilitar o bus master (BAR1 control).

### 6.5 Tocar PCM via DMA (bus master)

O AC'97 toca PCM via DMA (bus master). O driver aloca um buffer de áudio (ex: 48 kHz, 16-bit, estéreo), aloca o BDL (8 bytes por entrada), configura o BAR1 (BDL base, LVI, status, control), e habilita o bus master. O hardware faz o DMA do buffer para o codec, que toca o som.

### 6.6 Quirks por controlador

O AC'97 não é um padrão único de driver: o controlador varia (Intel ICH, VIA, ATI, ALi, etc.). O driver AC'97-universal.drv deve incluir quirks por controlador (vendor/device ID) para:
- Reset do controlador (alguns controladores precisam de reset específico).
- Configuração do codec (alguns codecs precisam de configuração específica).
- Taxa de amostragem (alguns controladores suportam taxas diferentes).
- DMA (alguns controladores têm limitações de DMA).

Os quirks são aplicados com base no vendor/device ID do controlador (via PCI).

## 7. CRITÉRIOS DE ACEITE

O driver High-Definition-Audio.drv compila sem warnings. O driver AC'97-universal.drv compila sem warnings. O driver manager faz o match PCI (class 0x04, subclass 0x01 ou 0x03) e carrega o driver correto. O áudio core expõe audio_open, audio_write, audio_close, audio_set_volume, audio_set_mute. O driver HDA inicializa o controlador (reset, CORB/RIRB, codec, widgets, BDL/DMA). O driver HDA toca PCM via DMA. O driver AC'97 inicializa o controlador (reset, BAR0/BAR1, codec, BDL/DMA). O driver AC'97 toca PCM via DMA. O userland usa o áudio core sem saber qual driver está por baixo.

## 8. RISCOS E LIMITAÇÕES

AC'97 fragmentado: controladores diferentes (Intel, VIA, ATI, ALi); mitigação: quirks por controlador. Codec HDA variado: topologia diferente; mitigação: enumeração de widgets e descoberta de caminho de saída. DMA: alinhamento e endereço físico; mitigação: dma_alloc com alinhamento. Interrupções: HDA e AC'97 usam interrupções; mitigação: implementar IRQ (ou polling na primeira versão). Sample rate: alguns controladores suportam taxas diferentes; mitigação: configurar taxa suportada.

## 9. ROADMAP DOS DRIVERS DE ÁUDIO

Fase 1: áudio core (audio_open, audio_write, audio_close). Fase 2: driver HDA (controlador, CORB/RIRB, codec, widgets, BDL/DMA). Fase 3: driver HDA (volume, mute). Fase 4: driver AC'97 (controlador, codec, BDL/DMA). Fase 5: driver AC'97 (quirks por controlador). Fase 6: integração com o userland (apps, terminal, navegador).

## 10. ADRs DOS DRIVERS DE ÁUDIO

AUDIO-1: dois drivers de áudio (High-Definition-Audio.drv e AC'97-universal.drv). AUDIO-2: detecção via PCI (class 0x04, subclass 0x01 ou 0x03). AUDIO-3: interface de áudio core comum. AUDIO-4: HDA implementado primeiro (padrão bem documentado). AUDIO-5: AC'97 implementado depois, com quirks por controlador. AUDIO-6: DMA (BDL) para tocar PCM. AUDIO-7: volume/mute via codec. AUDIO-8: driver manager faz o match PCI e carrega o driver correto. AUDIO-9: userland usa o áudio core sem saber qual driver está por baixo. AUDIO-10: interrupções (ou polling na primeira versão).

## 11. Status da implementação (áudio core — Fase 1 concluída)

O áudio core vive no kernel (`kernel/rust/kbase/src/audio.rs`): estado
de volume/mudo + registro **dinâmico** de dispositivos de saída
reconhecidos (até 8, nomes de até 39 bytes + NUL). **Os dispositivos
aparecem automaticamente conforme o reconhecimento**: cada driver .drv
registra o que identifica no hardware (ex.: DAC de codec →
"Alto-falantes (HDA)", pin HDMI → "HDMI Audio") e o menu de volume da
topbar consulta a lista via syscalls — nada hardcoded no userland,
como no Windows.

Syscalls (não-gateadas, userspace de confiança):

| # | Syscall | Semântica |
|---|---------|-----------|
| 136 | audio_set_volume(v) | 0-100 (clamp); repassa ao .drv registrado |
| 137 | audio_get_volume() | valor atual (default 70) |
| 138 | audio_set_mute(m) | m != 0 silencia; repassa ao .drv |
| 139 | audio_get_mute() | 0/1 |
| 140 | audio_set_device(idx) | seleciona saída; repassa ao .drv |
| 141 | audio_get_device() | idx atual |
| 142 | audio_get_ndevices() | dispositivos reconhecidos |
| 143 | audio_get_devname(out, max) | copia o nome atual (NUL); -> n bytes |

Integração de drivers (.drv) via KernelApi — **ABI 3 (append-only)**:
- `audio_register(exports)` — tabela de ops C [init, set_volume,
  set_mute, set_device]; o core repassa as chamadas ao driver ativo;
- `audio_add_device(name, len)` — registra uma saída reconhecida e
  retorna o idx. O dispositivo aparece sozinho no menu de volume.

UI da topbar (ícone + menu com slider/mudo/saída): implementada —
`CMD_TOPBAR_HINT=4` (a1: 0=fecha, 1=abre, 2=set volume a2=0..100,
3=mudo, 4=próxima saída). Sem hardware/áudio/drivers no momento, o
menu mostra "Nenhum dispositivo" — a lista se preenche conforme o
reconhecimento.

## 12. Drivers implementados (milestone 1: reconhecimento + volume/mute)

Ambos seguem o contrato .drv (module_entry + KernelApi) e registram
dispositivos no audio core, que os expõe automaticamente no menu:

- **audiohda.drv** (controller class 04 sub 03): GCAP/GCTL (reset
  com polling de readback), CORB/RIRB 256 entradas (tamanhos por
  capability; handshake de reset CORBRP/RIRBWP), verbs via CORB com
  throttle RINTCNT=1 + limpeza RIRBSTS (W1C) em polling, enumeração
  root → AFG → widgets (Node Count = `start_nid<<16 | count`),
  pins de saída (line-out/speaker/HP) com caminho até DAC com amp →
  power D0 + out-enable → `audio_add_device`. Volume/mudo via
  `SET_AMP_GAIN_MUTE` (12b/4b verificados em bhyve, QEMU e
  azalia/OpenBSD).
- **audioac97.drv** (controller class 04 sub 01): BAR0 = NAM e
  BAR1 = NABM por I/O de portas (**KernelApi ABI 4**:
  `pio_in`/`pio_out` append-only), cold reset + poll `PCR`
  (GLOB_STA bit8), semáforo `ACC_SEMA`, vendor ID `0x7C/0x7E`,
  volume/mudo por atenuação de 5 bits/canal em Master `0x02` e
  PCM Out `0x18` (sequência verificada no Linux `intel8x0.c` e no
  modelo do QEMU).

Regra de registro das ops: um driver só chama `audio_register`
**depois** de reconhecer um dispositivo — os dois .drv carregam
juntos e o último registro vence no core; registrar sem hardware
roubaria as ops de quem reconheceu.

Validado no QEMU: `-device intel-hda -device hda-duplex` →
vendor `1AF40022`, "Saida de linha (HDA)"; `-device ac97` →
vendor `83847600`, "Alto-falantes (AC'97)". Sem dispositivo, o
menu mostra "Nenhum dispositivo".

Pendente (fase 2): streaming PCM dos dois drivers (BDL/stream
descriptors no HDA; buffer descriptors no AC'97) — hoje volume/mute
agem nos registradores do codec, sem saída de som.

Fim do documento.