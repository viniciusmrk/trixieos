# Drivers `.drv` — formato e critérios por subsistema

Arquivos de driver carregável usam a extensão **`.drv`** (nunca
`.mod`). O formato binário continua o do loader (`mod_header_t`:
magic `MODU`, versão, tamanho, entry/exit, deps, checksum) —
mudou a convenção de nome e a disciplina de classificação.

## Critérios comuns a todo `.drv`

1. **Match declarativo** em `driver_t`: vendor/device (0xFFFF = qualquer)
   e/ou classe/subclasse/prog-if (0xFF/-1 = qualquer), ou VID/PID+classe
   no caso USB. A classe PCI decide o subsistema (enum `DRV_SUB_*` em
   `kernel/include/kernel/driver.h`); subclass/prog-if refinam.
2. **Probe honesto**: sem o hardware, retorna erro e o boot continua —
   driver ausente nunca derruba o sistema.
3. **Registra uma interface com o subsistema** e nada além dela
   (framebuffer/GPU via IronGFX, bloco via VFS, rede via pilha IP,
   áudio via dispositivo de áudio). Driver não inventa syscall própria.
4. **Remove limpo**: desfaz IRQ/DMA/mapas ao sair.
5. **Validação no load**: magic, versão, tamanho e checksum conferidos
   pelo loader; `module_load_all` só aceita linhas terminadas em `.drv`.
6. **Implementação em Rust** (padrão atual dos drivers embutidos),
   atrás de shim C fino quando precisar exportar símbolo C.
   Código DMA/MMIO compila em `-O0`.
7. **DMA alocado, nunca estático**: buffers de DMA (ring, scratch,
   fences) nascem de `alloc_page(s)` em runtime — o físico sai
   direto do ponteiro (identidade PMM documentada), sem tradução
   VA→phys no escuro e sem arrays gigantes na BSS do módulo.
8. **Contrato com o loader**: ELF `ET_DYN` PIC; o loader aplica
   apenas RELATIVE/GLOB_DAT/JUMP_SLOT (e 64/PC32/32 defensivos),
   valida bounds de phdrs e `RELAENT`, resolve só a ksym mínima
   (`memcpy`/`memset`/string) e chama `drv_entry(api)` uma vez.
   Depois disso o módulo não toca o loader de novo.

## GPU (classe PCI 0x03)

- **Marca**: classe 0x03 (0x00 VGA, 0x01 XGA, 0x02 3D); vendor/device
  refinam (ex.: Intel 8086:0A16, Bochs 1234:1111).
- **Responsabilidade**: modos/scanout do display, engines de
  aceleração 2D/3D, GGTT/aperture, cursor HW, flip/vblank, backlight.
- **Oferece**: um **backend executor atrás do IronGFX** — nunca API
  pública. Quem chama de fora enxerga só `irongfx_*`/`fx_*`.
- **Não faz**: desenho de janelas, composição, política de damage
  (isso é IronGFX + servidor gráfico).
- **Atual**: `intel-HSW-GPU` (Intel BCS/RCS via IronGFX; modulo
  ELF PIC carregado do manifesto `/system/driver/drivers.txt`,
  fora do link do kernel — sem o `.drv` o boot sobe no BasicGfx), `bochs` (QEMU, ainda embutido como probe).
  registrado no nucleo de drivers por match PCI 8086/classe 0x03 e
  empacotado na imagem em `/system/drivers/gpu/intel-HSW-GPU.drv`
  — payload da build atual com entry stub; a execucao pelo loader
  (PIC/simbolos resolvidos) e' a etapa seguinte, e o codigo segue
  linkado embutido vinculando por match), `bochs` (QEMU).
  O **BasicGfx não é driver de GPU de hardware**: é o executor
  genérico de framebuffer GOP embutido, fallback quando nenhum
  `.drv` de GPU vincula.

## Áudio (classe PCI 0x04)

- **Marca**: classe 0x04 (0x01 = HD Audio, 0x03 = dispositivo de
  áudio); USB Audio = classe 0x01/subclasse 01-03 em dispositivos USB.
- **Responsabilidade**: link do codec (HDA: CORB/RIRB), streams PCM
  com DMA circular, negociação de formato (taxa/canais/bits),
  IRQ de conclusão/underrun.
- **Oferece**: dispositivo de áudio (playback/capture) ao subsistema
  de áudio do kernel.
- **Não faz**: mixagem, efeitos ou política de reprodução (fica acima
  do driver). Driver só move PCM entre memória e hardware.

## Rede (classe PCI 0x02)

- **Marca**: classe 0x02 (0x00 = Ethernet); USB CDC-ECM/RNDIS idem
  em dispositivos USB.
- **Responsabilidade**: MAC/link (up/down, velocidade), filas TX/RX
  com DMA de pacotes, IRQ ou polling de recepção.
- **Oferece**: interface de rede registrada (nome, MAC, MTU) para a
  pilha de rede acima dele.
- **Não faz**: IP, ARP além do mínimo do enlace, roteamento, sockets
  (tudo isso é da pilha, não do `.drv`).

## Demais subsistemas (mesma disciplina)

| Subsistema | Classe PCI | Driver faz | Registra |
|---|---|---|---|
| Bloco | 0x01 (AHCI 0106, NVMe 0108) | portas/FIS ou filas NVMe, DMA de setores | `block_device` (ex.: `sata0`) |
| USB host | 0x0C/0x03 | xHCI/EHCI/OHCI: rings, slots, enumeração | `usb_hcd_ops` |
| Entrada | 0x09 / HID USB / PS2 | decodifica eventos de teclado/mouse | fila de eventos de entrada |

## Essenciais embutidos vs `.drv` por vendor

Alguns drivers são **essenciais e embutidos no kernel** — nunca
`.drv` carregável:

- **BasicGfx** (framebuffer GOP + executor genérico + fallback):
  é o piso gráfico mínimo de toda máquina, com ou sem GPU vendor.
  Sem ele não há console, boot gráfico nem fallback de desenho.
- Núcleo (sched, VMM, PMM, heap, USB host essencial, AHCI de boot
  quando aplicável pelo desenho atual): idem.

Os **`.drv` de vendor são sob demanda, selecionados pelo match PCI
em runtime** — a imagem pode conter vários, mas só o da máquina
presente vincula:

- máquina **Intel** → só o `.drv` Intel de GPU carrega; AMD/NVIDIA
  nem são sondados (`pci_probe_all` só chama `probe` em match de
  vendor/device/classe — vendor diferente falha antes do probe);
- máquina **AMD/NVIDIA** → idem, só o `.drv` dela; o Intel é ignorado;
- **nenhuma** GPU vendor reconhecida → sistema sobe no BasicGfx
  embutido (GOP + desenho CPU), sem erro de boot.

O mesmo vale para áudio/rede: o `.drv` só vincula com o hardware
presente; ausente, o subsistema sobe sem aquele dispositivo.

Tudo do SO no rootfs fica sob **`/system`** (unificado — não
existe `/system` em inglês na imagem).

O boot carrega os `.drv` do manifesto `/system/driver/drivers.txt`
(gerado no build a partir dos arquivos empacotados): para cada
linha, o loader lê o subsistema do header e despacha para o loader
registrado do subsistema (GPU = shim igpu). Driver novo de vendor
entra com arquivo no manifesto + loader do subsistema — sem tocar
o boot.

## Regra de decisão

1. A **classe PCI** escolhe o subsistema (`DRV_SUB_*`).
2. **Subclasse/prog-if e IDs** escolhem o `.drv` concreto.
3. O **probe** confirma capacidade (engine responde, BAR mapeia,
   link sobe); falhou, o próximo `.drv` da fila tenta.
4. **Função PCI separada = driver separado**: uma GPU com função de
   áudio HD embutida tem dois `.drv` — um de GPU na função de vídeo,
   um de áudio na função de áudio.
