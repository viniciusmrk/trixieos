# MANUAL COMPLETO DO SISTEMA — TrixieOS (SEM VESA, BOOT VIA GRUB-UEFI/GOP)

> **ATUALIZAÇÃO (dez/2026)**: o kernel foi portado **100% para Rust**
> (não restam `.c` no kernel; asm só em `boot/isr/syscall/trampoline/
> gdt_flush`). Onde este manual diz "C11", leia "Rust (crates em
> `kernel/rust/*`, exports C via aliases `#[no_mangle]`). O driver
> Intel atual foi reescrito do **PRM Haswell** (builds #1031+) e o
> BasicGfx hoje é executor de raster/fallback: framebuffer, damage,
> winbufs, present e flip pertencem ao **IronGFX**, e o flip de
> scanout está desligado por decisão (present por cópia BCS
> sincronizada). Ver `README.md` e `docs/PLANO-PRM-WINDOWS.md`.

Este documento único contém todas as especificações do TrixieOS: arquitetura, boot, kernel, SMP, módulos, sistema de arquivos, drivers, basicgfx, GUI, terminal, fontes e roadmap. O sistema é construído do zero com GRUB-UEFI, kernel 64 bits (x86_64) com SMP, módulos (.drv) carregados independentemente, partição ext3, drivers genéricos (AHCI, xHCI, EHCI), basicgfx maduro, GUI inspirada no macOS e terminal estilo Linux. O VESA foi removido: o framebuffer é obtido exclusivamente via Multiboot2 tag 8 (GOP em UEFI), eliminando o código legado de BIOS/VBE.

## 1. VISÃO GERAL E DECISÕES

O TrixieOS é um sistema operacional modular de 64 bits (x86_64), com boot via GRUB-UEFI, kernel com SMP ativado, módulos (.drv) carregados independentemente, partição ext3 (com journaling), drivers genéricos para SATA AHCI, USB xHCI e USB EHCI, basicgfx maduro, GUI inspirada no macOS, e terminal estilo Linux. O kernel é escrito em Rust (freestanding) com stubs NASM de boot/syscall. O sistema é modular: drivers essenciais embutidos, drivers opcionais como módulos. O boot pode ser feito de dispositivos SATA (disco interno) ou USB (pendrive).

Decisão registrada: o VESA foi removido do projeto. O framebuffer é obtido exclusivamente via Multiboot2 tag 8 (GOP em UEFI). Não há código VESA/VBE no kernel. O boot é UEFI-only (sem BIOS legado). O GRUB configura o modo gráfico via GOP e passa o framebuffer para o kernel. O kernel lê a tag 8 e inicializa o basicgfx. Se a tag 8 estiver ausente ou inválida (fb_type != 1), o kernel aborta (panic documentado). Não há fallback para modo texto (EGA) nem para VESA.

## 2. BOOT VIA GRUB-UEFI (SEM VESA)

O boot é feito via GRUB-UEFI. O GRUB é instalado na partição EFI (FAT32) e configura o modo gráfico via GOP (UEFI), passando o framebuffer para o kernel via Multiboot2 tag 8. O kernel lê a tag 8 e inicializa o basicgfx. O GRUB também carrega o kernel.elf e os módulos (.drv) do disco.

Estrutura de partições: Partição 1 (EFI): FAT32, ~100 MiB, contém GRUB e o kernel.elf. Partição 2 (Sistema): ext3, resto do disco, contém /system, /aplicativos, /usuario.

O grub.cfg tem menuentry para o kernel, com set gfxmode (1920x1080x32, 1366x768x32, 1024x768x32) e `multiboot2 /boot/kernel.elf root=UUID=<uuid>`. O `root=UUID=` identifica a partição root ext3/ext2 de forma determinística; o kernel lê a cmdline Multiboot2 (tag 1) e usa esse UUID para selecionar o volume. Se o UUID não for encontrado, o kernel faz fallback para auto-scan. O GRUB carrega os módulos (.drv) do disco via module2 (ou o kernel carrega via driver manager).

A tag 8 do Multiboot2 tem a estrutura: type (8), size, address (endereço físico do framebuffer), pitch (bytes por linha), width, height, bpp (32 ou 24), fb_type (1 = RGB, 2 = EGA text), reserved. O kernel verifica fb_type == 1 (RGB). Se for 2 (EGA text), o GRUB não entrou em modo gráfico — o kernel aborta.

## 3. KERNEL 64 BITS COM SMP

O kernel é 64 bits (x86_64), escrito em Rust (freestanding) com stubs NASM de boot/syscall. Ele roda em Long Mode (modo 64 bits), com paginação de 4 níveis (PML4), GDT 64 bits, IDT 64 bits, e syscall/sysret (para userland futuro). O kernel usa registradores de 64 bits, endereçamento de 64 bits, e SSE2 para operações vetoriais (swap, blending). O kernel tem SMP ativado: todos os núcleos são acordados no boot (INIT-SIPI-SIPI), e o scheduler distribui tarefas entre eles. O kernel tem per-CPU data, spinlocks, Local APIC Timer (preempção por núcleo) e scheduler SMP (runqueue por núcleo).

Sequência de inicialização SMP: BSP (Bootstrap Processor) inicializa GDT, IDT, PMM, VMM, heap. BSP lê ACPI MADT para descobrir os APIC IDs dos APs. BSP envia INIT-SIPI-SIPI para cada AP (com polling). APs acordam no trampolim, configuram pilha, e entram no scheduler. BSP e APs rodam o scheduler SMP.

## 4. MÓDULOS (.DRV) INDEPENDENTES DO KERNEL

O kernel suporta módulos (.drv) carregados independentemente. O driver manager escaneia `/system/driver/**/*.drv` no boot, lista cada driver encontrado no log e carrega despachando pelo subsistema declarado no header (sem loader registrado, pula com log). Cada módulo tem header (magic, version, size, entry_offset, exit_offset, deps_count, deps_offset, checksum, name[32]). O módulo é carregado via VFS (lê o arquivo .drv do disco), validado (magic, version, checksum), alocado em memória (kmalloc), e tem module_init chamado. O módulo registra símbolos via ksym_export, e outros módulos buscam via ksym_lookup. Falha em módulo não derruba o boot (loga e continua).

Formato do módulo: Header (64 bytes): magic (0x4D4F4455), version (1), size, entry_offset, exit_offset, deps_count, deps_offset, checksum (CRC32), name[32], reserved[4]. Tabela de dependências (opcional): nomes dos módulos requeridos. Código (.text), dados (.data, .rodata), BSS (.bss).

O kernel exporta o kernel_api_t com as funções essenciais (kmalloc, kfree, memcpy, strlen, inb, outb, pci_read_config, pci_find_class, mmio_map, dma_alloc, accel_register, ksym_export, ksym_lookup, klog, get_ticks, sleep_ms, usb_register_hcd, usb_control_transfer, usb_bulk_transfer, usb_interrupt_transfer, usb_list_devices).

## 5. PARTIÇÃO DO SISTEMA EXT3

A partição do sistema é formatada em ext3 (não ext2). O ext3 é o ext2 com journaling (diário), que garante a integridade dos dados após uma queda de energia. O driver ext3 é uma evolução do driver ext2, com o journal (JBD) adicionado. O ext3 lê o superbloco (offset 1024), os group descriptors, os inodes, os blocos de dados, e o journal (para recuperação após falha). O ext3 é embutido no kernel (não módulo), porque o rootfs precisa dele para montar a partição. O kernel pode receber `root=UUID=<uuid>` pela cmdline Multiboot2 e comparar com `s_uuid` do superbloco; na ausência/correspondência não encontrada, varre todos os `block_device` registrados (AHCI/USB MSC) procurando GPT/MBR/ext2-ext3.

A estrutura de pastas: /system (kernel, modules, config, libraries, drivers, fonts, themes), /aplicativos (pacotes de aplicativo `.txpk`), /usuario (trixie, desktop, documentos, etc.), /tmp, /var, /dev, /proc, /mnt. Cada aplicativo é um arquivo `nome.txpk` (tar/ustar) contendo `manifest.txpk` (metadados: `name`, `version`, `exec`, `icon`, `author`, `deps`), `bin/` (executável), `resources/` e `files/`. No boot/scan, o kernel extrai o pacote para `/aplicativos/.cache/<id>/` e resolve `exec` relativo ao cache.

## 6. DRIVERS GENÉRICOS: SATA AHCI, USB XHCI, USB EHCI

Os drivers são genéricos (sem quirks de fabricante). Eles usam as especificações padrão (AHCI 1.3.1, xHCI 1.1, EHCI 1.0) e funcionam em controladores de qualquer fabricante (Intel, AMD, VIA, ASMedia, Renesas, etc.).

SATA AHCI: o driver AHCI lê os registradores ABAR (BAR5), inicializa as portas, e usa comandos FIS para ler/escrever setores. Ele registra um block_device_t que o VFS/ext3 usa. O AHCI é embutido no kernel (essencial para o rootfs).

USB xHCI: o driver xHCI genérico inicializa o controlador (ownership universal, reset, command ring, event ring, DCBAA), enumera dispositivos, e implementa usb_hcd_ops_t. Ele cobre dispositivos USB 3.0 e USB 2.0 (retrocompatibilidade). O xHCI é embutido no kernel (essencial para boot em pendrive). Para boot pelo pendrive, o xHCI inclui suporte USB Mass Storage (MSC, classe 08/06/50, BOT/SCSI) com `TEST UNIT READY/INQUIRY/READ CAPACITY/READ(10)/WRITE(10)`, registrando o dispositivo como `block_device` para o VFS/ext3.

USB EHCI: o driver EHCI genérico inicializa o controlador (reset, periodic list, async list), enumera dispositivos, e implementa usb_hcd_ops_t. Ele cobre dispositivos USB 2.0. EHCI/UHCI são detectados, mas MSC sobre EHCI/UHCI ainda não está implementado; boot por USB depende de caminho xHCI no estado atual.

## 7. IRONGFX (API PÚBLICA) + BASICGFX (EXECUTOR)

O IronGFX é a API pública de desenho/apresentação do kernel e de userspace: superfícies mapeadas, damage, filas/fences, submissões copy/fill/present e decisão CPU×GPU. As syscalls, o boot, a IPI de render e o servidor gráfico chamam apenas `irongfx_*`/`fx_*`.

O BasicGfx é só o driver executor genérico de framebuffer, chamado pela fachada IronGFX: GOP via Multiboot2 tag 8, front/back buffers, winbufs, primitivas básicas por CPU/fallback, fila básica de renderização e plumbing de present/flip de baixo nível. Ele não é a API pública nem dono das decisões de submissão/aceleração; quando há BCS disponível, o IronGFX/IGPU executa copy/fill/present pela GPU.

O executor usa stride dinâmico (pitch), nunca assume 1024x768. Ele suporta múltiplas resoluções (Full HD, HD, 1366x768, 1024x768) via tag 8 do Multiboot2.

## 8. GUI INSPIRADA NO MACOS

A GUI é inspirada no macOS, com barra superior, dock inferior, menu do sistema e janelas no estilo moderno escuro. A barra superior fica no topo da tela, com "TrixieOS" à esquerda (abre o menu do sistema) e relógio à direita. O dock fica centralizado na parte inferior, com ícones dos aplicativos; a área de trabalho não exibe ícones (acesso pelos apps no dock/menu). O menu do sistema abre ao clicar em "TrixieOS", com lista de aplicativos, atalhos para Configurações e Sobre o TrixieOS, e opções de energia. As janelas têm barra de título escura, traffic lights no canto superior esquerdo (fechar/minimizar/maximizar) e área de conteúdo. Os ícones são desenhados no basicgfx (bitmap ou vetorial).

A GUI é construída sobre o basicgfx (não sobre o libbasicgfx). O basicgfx tem as primitivas (fill_rect, draw_line, draw_text, blit), e a GUI usa essas primitivas para desenhar a barra superior, o dock, o menu, as janelas e os ícones. A GUI tem um gerenciador de janelas (foco, arrastar, sobrepor) e um compositor (blending, sombras). A GUI é embutida no kernel (não módulo) e inicializada na Fase E do boot.

## 9. TERMINAL ESTILO LINUX

O terminal tem aparência de Linux: fonte monoespaçada (PSF2, Terminus), cores (preto, branco, verde, vermelho, azul, amarelo), prompt (trixie@trixieos:~$), comandos (ls, cat, cd, mount, umount, mkdir, rm, echo, help, clear, etc.). O terminal é uma janela da GUI, com barra de título e área de conteúdo. O terminal usa o basicgfx para desenhar o texto (draw_text) e o cursor (piscante). O terminal tem scroll (histórico de comandos) e edição de linha (backspace, setas).

O terminal é embutido no kernel (não módulo) e inicializado na Fase E do boot. Ele usa a libc ring 0 (string, stdlib, stdio) para processar os comandos. O terminal acessa o VFS (ext3) para ler/escrever arquivos. O terminal é a interface principal do sistema (além da GUI).

## 10. FONTE PSF2 COM ACENTOS

O TrixieOS adota uma fonte PSF2 (PC Screen Font) com tabela Unicode embutida no kernel para suporte a acentos em português. A fonte é embutida via objcopy e o basicgfx faz a decodificação UTF-8 e o lookup na tabela para renderizar os caracteres acentuados. O terminal e a GUI usam a mesma fonte. A fonte recomendada é a Terminus (ter-u16n.psf ou ter-u16b.psf), que tem cobertura para português. Os acentos do português (á, é, í, ó, ú, ã, õ, ç, à) estão no bloco Latin-1 Supplement da Unicode (U+00C0 a U+00FF).

O basicgfx_draw_text recebe uma string UTF-8 e decodifica para code points Unicode. A decodificação é feita byte a byte: se o byte for < 0x80, é ASCII (1 byte); se for 0xC0-0xDF, é 2 bytes (Latin-1 Supplement); se for 0xE0-0xEF, é 3 bytes; se for 0xF0-0xF7, é 4 bytes. O basicgfx monta o code point e usa a tabela Unicode da PSF para encontrar o glifo. Se o code point não estiver na tabela, o basicgfx desenha um caractere de fallback ('?').

## 11. SEQUÊNCIA DE BOOT (SEM VESA)

UEFI inicializa o hardware, carrega o GRUB da partição EFI. GRUB configura o modo gráfico (GOP), carrega o kernel.elf e os módulos (.drv). GRUB passa o controle para o kernel (Multiboot2 tag 8 = framebuffer). Kernel verifica a tag 8 (fb_type == 1). Se inválida, panic. Kernel inicializa GDT, IDT, PMM, VMM, heap, libc, timer, log (Fase A). Kernel inicializa PCI, config (Fase B). Kernel inicializa SMP (acorda os APs, configura per-CPU, scheduler). Kernel inicializa drivers essenciais: AHCI, block, USB Core, xHCI, EHCI (Fase C). Kernel registra dispositivos de bloco (AHCI e, quando disponível, USB MSC xHCI). Kernel lê `root=UUID=` da cmdline Multiboot2 e monta o rootfs ext3 no dispositivo/partição correspondente; se não encontrar, faz fallback por auto-scan. Kernel inicializa o basicgfx com a tag 8 (Fase C). Kernel carrega os módulos (.drv) via driver manager (Fase D). Kernel inicializa a GUI (barra superior, dock, menu TrixieOS, janelas) e o terminal (Fase E). Kernel entra no idle loop (SMP).

## 12. CRITÉRIOS DE ACEITE

GRUB-UEFI carrega o kernel.elf e os módulos (.drv). Kernel verifica a tag 8 (fb_type == 1) e aborta se inválida. Kernel 64 bits inicializa em Long Mode. Kernel inicializa SMP (todos os núcleos acordados). Módulos (.drv) são carregados independentemente do kernel. Partição ext3 é montada em / (rootfs). Driver AHCI genérico lê/escreve setores. Driver xHCI genérico enumera dispositivos USB 3.0 e 2.0. Driver EHCI genérico enumera dispositivos USB 2.0. Boot em SATA funciona. Boot em USB funciona. basicgfx maduro funciona (double buffer, dirty rects, SSE2, blending, AA, texto, imagens, paths). GUI estilo macOS funciona (barra superior, dock, menu TrixieOS, janelas traffic lights, ícones, temas). Terminal estilo Linux funciona (fonte monoespaçada, cores, prompt, comandos). Fonte PSF2 com acentos funciona (á, é, í, ó, ú, ã, õ, ç, à). Não há código VESA/VBE no kernel.

## 13. RISCOS E LIMITAÇÕES

SMP complexo: requer scheduler, per-CPU, locks; mitigação: implementar em fases (Fase 5.2+). Módulos com ABI instável: módulos quebram; mitigação: versionar kernel_api_t. Ext3 com journaling: complexo; mitigação: implementar após ext2 (Fase 1.5). AHCI genérico: pode falhar em hardware específico; mitigação: adicionar quirks conforme necessário. xHCI genérico: pode não rotear portas USB 2.0 em Intel Série 8; mitigação: usar pendrive USB 3.0 ou adicionar quirk Intel no futuro. EHCI genérico: pode falhar em hardware específico; mitigação: adicionar quirks conforme necessário. Boot em USB: depende do firmware UEFI e do caminho USB controlando o dispositivo; xHCI MSC (BOT/SCSI) está implementado, mas EHCI/UHCI MSC ainda não; mitigação: testar em QEMU e hardware real, preferir porta/controlador xHCI. GUI estilo macOS: complexa; mitigação: implementar em fases (barra superior, dock, menu, janelas). Terminal estilo Linux: complexo; mitigação: implementar comandos essenciais primeiro. Fonte PSF2: tamanho do kernel; mitigação: fonte pequena (8x16 ou 16x32). Sem VESA: boot UEFI-only; mitigação: usar GOP via tag 8, panic documentado se inválida.

## 14. ROADMAP DO SISTEMA (SEM VESA)

Fase 0: Fundação (GDT, IDT, PMM, VMM, heap, libc, timer, log). Fase 1: Drivers essenciais (PCI, AHCI, block, VFS, ext3). Fase 2: SMP (per-CPU, spinlocks, scheduler, Local APIC Timer). Fase 3: USB (USB Core, xHCI genérico, EHCI genérico, HID, MSC). Fase 4: Módulos (driver manager, module loader, ksym). Fase 5: basicgfx maduro (framebuffer via tag 8, double buffer, dirty rects, SSE2, blending, AA, texto, imagens, paths, gradientes, temas). Fase 6: GUI estilo macOS (barra superior, dock, menu TrixieOS, janelas traffic lights, ícones, temas). Fase 7: Terminal estilo Linux (fonte monoespaçada, cores, prompt, comandos). Fase 8: Fonte PSF2 com acentos (Terminus, decodificação UTF-8). Fase 9: Userland (syscalls, processos, libc userland). Fase 10: Drivers opcionais (rede, áudio, GPU). Fase 11: Polimento (instalador, documentação, temas).

## 15. ADRs DO SISTEMA (SEM VESA)

SYS-1: GRUB-UEFI como bootloader oficial (sem BIOS legado). SYS-2: VESA removido; framebuffer obtido exclusivamente via Multiboot2 tag 8 (GOP em UEFI). SYS-3: Kernel 64 bits (x86_64) com SMP ativado. SYS-4: Módulos (.drv) carregados independemente do kernel. SYS-5: Partição do sistema em ext3 (com journaling). SYS-6: Drivers genéricos para SATA AHCI, USB xHCI, USB EHCI (sem quirks de fabricante). SYS-7: Suporte a boot em dispositivos SATA e USB. SYS-8: basicgfx bem maduro (núcleo da camada gráfica). SYS-9: GUI inspirada no macOS (barra superior, dock, menu TrixieOS, janelas traffic lights). SYS-10: Terminal estilo Linux (fonte monoespaçada, cores, prompt, comandos). SYS-11: Fonte PSF2 com tabela Unicode (Terminus) para acentos em português. SYS-12: Fallback universal para software (basicgfx) em máquinas sem driver de GPU. SYS-13: Testar em QEMU (UEFI) e hardware real antes de cada fase. SYS-14: Documentação viva (este manual é atualizado a cada decisão). SYS-15: Sem VESA; boot UEFI-only; panic documentado se a tag 8 for inválida. SYS-16: Não há código VESA/VBE no kernel. SYS-17: Root selecionado por `root=UUID=<uuid>` na cmdline Multiboot2; kernel compara `s_uuid` do ext2/ext3 e, se não encontrar, faz fallback por auto-scan em todos os block devices.

## 16. STATUS DE IMPLEMENTAÇÃO (ATUAL)

- **Fase 0 (Fundação)**: concluída — GDT/IDT/PMM/VMM/heap/PIT/teclado/mouse/serial/log.
- **Fase 1 (Drivers essenciais)**: parcial/concluída base — PCI, AHCI read/write, blk cache, MBR/GPT, ext2/ext3 mount/journal replay, VFS, ext3 RW básico (sem JBD2 completo para writes), seleção de root por `root=UUID=` (cmdline Multiboot2) com fallback auto-scan em todos os block devices.
- **Fase 2 (SMP)**: concluída base — AP bringup, LAPIC/IOAPIC, scheduler, syscall por CPU.
- **Fase 3 (USB)**: parcial — USB core/xHCI/EHCI/UHCI detect; HID boot keyboard/mouse; xHCI MSC (BOT/SCSI) registra pendrive/disco USB como block device para mount do rootfs; quirk Intel PCH roteia portas USB2/USB3 para xHCI (XUSB2PR/USB3PSSEN) quando máscara presente; EHCI/UHCI MSC pendente; validação real-hw pendente.
- **Fase 4 (Módulos .drv)**: pendente/infra parcial — loader/símbolos não maduros como especificado.
- **Fase 5 (basicgfx maduro)**: em progresso — framebuffer Multiboot2 tag 8, double buffer, dirty rects com merge, SSE2 habilitado no boot (CR4.OSFXSR/OSXMMEXCPT), cópia de present com SSE2, alpha blending, linha AA (Wu), gradiente linear com dithering Bayer 4x4, BMP cache/scale, UTF-8 decode em draw_string; falta completar SSE2 fill/blend amplo, paths Bézier, compositor completo e cache de glifos PSF2 dedicado.
- **Fase 6 (GUI macOS)**: em progresso — barra superior, dock, menu "TrixieOS", janelas dark com traffic lights, apps externos em janelas; falta compositor/gerenciador de janelas completo e polimento.
- **Fase 7 (Terminal Linux)**: parcial — terminal externo em janela; faltam prompt Linux completo, histórico/edição rica e comandos completos.
- **Fase 8 (Fonte PSF2/acentos)**: parcial — font8x16 cobre Latin-1/acentos (áéíóúãõçà) e UTF-8 decode; falta adoção formal de PSF2 Terminus carregada como especificado.
- **Fase 9 (Userland)**: em progresso — GDT/TSS user, syscall/sysret, ELF64 loader, proc_exec síncrono, apps externos.
- **Fase 10 (Drivers opcionais)**: inicial — Intel iGPU/HD 4400: probe completo read-only no boot (PCI GGC/BDSM/MSAC/BAR2 + MMIO GMD_ID/GFX_MODE/pipe A/GGTT, zero escritas no GPU). Degraus seguintes: cursor HW, Blitter BCS atrás de flag, backlight via VBT, modesetting próprio (sempre com fallback GOP). Material anterior em `intel-hd-graphics-attic-20261115-224339/` (driver .drv com ring BCS, self-test e parser VBT). API de submissão/aceleração 2D batizada **IronGFX** (`irongfx_begin/emit_copy/emit_fill/end/wait_idle` sobre o BCS, padrão begin/advance do i915).
- **Fase 11 (Polimento)**: pendente.

Correções recentes: `sys_get_event` passou a não bloquear (usa `keyboard_try_getchar`), corrigindo congelamento de apps que fazem polling; Arquivos recebeu cursor/clique de mouse; GUI ajustada para tema escuro macOS com dock/menu.

Fim do documento.
