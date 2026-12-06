# Drivers de Chipset para Hardware Real - TrixieOS

## Visão Geral

Este documento descreve as diferenças entre os principais fabricantes de chipset e como o TrixieOS deve lidar com cada um durante a inicialização de drivers AHCI, USB e outros controladores.

## 1. Intel Chipsets (ICH / PCH)

### Famílias suportadas
- ICH6 (82801FB) - AHCI não disponível
- ICH7 (82801GB) - AHCI disponível
- ICH8 (82801HB) - AHCI disponível
- ICH9 (82801IB) - AHCI disponível
- ICH10 (82801JIR) - AHCI disponível
- PCH (5 Series, 6 Series, 7 Series, 8 Series, 9 Series, 100 Series, 200 Series, 300 Series)

### Registro PCI típico
- Vendor: 0x8086 (Intel)
- Classe: 0x01 (Storage), Subclasse: 0x06 (AHCI)
- ProgIF: 0x01 (AHCI 1.0)

### Quirks específicos
1. **Port routing**: Portas USB2/USB3 compartilhadas entre EHCI e xHCI. Registros XUSB2PR (0xD4) e USB3PSSEN (0xDC) controlam o roteamento.
2. **Staggered spin-up**: CAP.SSS indica suporte. Se não suportado, deve-se fazer COMRESET em cada porta.
3. **64-bit DMA**: Alguns ICH antigos não suportam DMA de 64 bits.
4. **SERR_INTERNAL**: Alguns chipsets Intel podem gerar SERR falso.

### Inicialização no TrixieOS
- Detectado via scan PCI (vendor=0x8086, class=0x01, subclass=0x06)
- ABAR mapeado em BAR5
- Habilitar HBA_GHC_AE antes de usar
- Port routing via XUSB2PR/USB3PSSEN para USB

### Referências
- Intel ICH7 Datasheet
- Intel 9 Series PCH Datasheet
- Linux: drivers/ata/ahci.c (board_ahci_pcs_quirk)

---

## 2. AMD Chipsets (SB / Hudson)

### Famílias suportadas
- SB600 (ATI) - AHCI disponível
- SB700 (ATI/AMD) - AHCI disponível
- SB800 (AMD) - AHCI disponível
- Hudson (AMD) - AHCI disponível

### Registro PCI típico
- Vendor: 0x1002 (AMD/ATI)
- Classe: 0x01 (Storage), Subclasse: 0x06 (AHCI)
- ProgIF: 0x01 (AHCI 1.0)

### Quirks específicos
1. **IGN_SERR_INTERNAL**: SB600/SB700/SB800 podem gerar SERR_INTERNAL falso. Deve-se ignorar (AHCI_HFLAG_IGN_SERR_INTERNAL).
2. **PMP (Port Multiplier)**: SB600 revisões A11/A12 não suportam PMP corretamente.
3. **64-bit DMA**: Alguns SB600 antigos não suportam DMA de 64 bits.
4. **COMRESET**: Pode ser necessário fazer hardreset antes de usar.

### Inicialização no TrixieOS
- Detectado via scan PCI (vendor=0x1002, class=0x01, subclass=0x06)
- AHCI_HFLAG_IGN_SERR_INTERNAL para SB600/SB700/SB800
- Timeout de 10s para disco giratório sair de BSY

### Referências
- AMD SB700/SB800 Register Reference Guide
- Linux: drivers/ata/ahci.c (board_ahci_sb700)

---

## 3. VIA Chipsets

### Famílias suportadas
- VT8237 family - PATA, não AHCI
- VT8251 - AHCI disponível
- VX800, VX800UT, VX900 - PATA/AHCI

### Registro PCI típico
- Vendor: 0x1106 (VIA)
- VT8251: classe 0x01, subclass 0x06 (AHCI)

### Quirks específicos
1. **Modo PATA**: Alguns VIA aparecem como PATA em vez de AHCI
2. **TCQ/NCQ**: Não suportado em alguns modelos
3. **Hotplug**: Limitado suporte

### Inicialização no TrixieOS
- Detectado via scan PCI (vendor=0x1106, class=0x01, subclass=0x06)
- Pode precisar de modo de compatibilidade PATA

### Referências
- Linux: drivers/ata/sata_via.c, drivers/ata/ahci.c

---

## 4. nVidia Chipsets (MCP)

### Famílias suportadas
- MCP65, MCP67, MCP68, MCP72, MCP73, MCP77, MCP78, MCP79, MCP7A, MCP82

### Quirks específicos
- Suporte AHCI disponível
- Quirks específicos de sata_nv

---

## 5. JMicron Chipsets

### Famílias suportadas
- JMB360, JMB361, JMB363, JMB365, JMB366

### Quirks específicos
- Geralmente controlador independente, não integrado ao chipset principal

---

## 6. Diferenças de Inicialização por Fabricante

### Sequência de inicialização AHCI (todos os fabricantes)

```
1. Detectar controlador via scan PCI
2. Ler BAR5 (ABAR)
3. Habilitar Memory Space + Bus Master no PCI command register
4. Mapear MMIO (ABAR)
5. Se AHCI não estiver ativo (GHC.AE = 0), habilitá-lo
6. Opcional: HBA hard reset (se chipset precisar)
7. Para cada porta implementada (PI):
   a. Aguardar SSTS.DET == 3 (link estabelecido)
   b. Se não, fazer COMRESET (SCTL.DET = 1, aguardar 1ms, SCTL.DET = 0)
   c. Aguardar link up (até 2s)
   d. Verificar signature (0x00000101 = SATA, 0xEB140101 = SATAPI)
   e. Port rebase (CLB, FB, serr, is)
   f. Iniciar porta (SUD, FRE, ST)
   g. IDENTIFY device
   h. Registrar dispositivo de bloco
```

### Diferenças críticas

| Fabricante | HBA Reset Necessário | Staggered Spin-up | 64-bit DMA | PMP | SERR falso |
|------------|---------------------|-------------------|------------|-----|------------|
| Intel ICH7+ | Não | Sim (geralmente) | Sim | Sim | Raro |
| Intel ICH6 | Não | Não | Não | Não | Não |
| AMD SB600/700/800 | Às vezes | Às vezes | Às vezes | Limitado | Sim (IGN) |
| VIA VT8251 | Às vezes | Não | Não | Não | Não |
| JMicron | Não | Não | Sim | Sim | Não |

---

## 7. Diferenças de Inicialização USB (xHCI/EHCI)

### xHCI (USB 3.0)
- Detecção: classe 0x0C, subclass 0x03, progIF 0x30
- Requer MSI ou MSI-X para interrupções (ou polling)
- Port routing via chipset registers (Intel XUSB2PR, USB3PSSEN)
- Dispositivos LS/FS precisam de hub (TT)

### EHCI (USB 2.0)
- Detecção: classe 0x0C, subclass 0x03, progIF 0x20
- Companheiro de UHCI/OHCI para dispositivos LS/FS
- BIOS handoff pode ser necessário

### UHCI/OHCI (USB 1.1)
- Detecção: classe 0x0C, subclass 0x03, progIF 0x00
- Apenas dispositivos LS/FS

### Ordem recomendada
1. Detectar xHCI primeiro (USB 3.0)
2. Detectar EHCI segundo (USB 2.0)
3. Detectar UHCI/OHCI terceiro (USB 1.1)
4. Se xHCI falhar, tentar rotear portas para EHCI

---

## 8. Implementação no TrixieOS

### drivers/sata/ahci.c (atualizado)
- ✅ Detecção de portas com link up (até 2s)
- ✅ Espera disco sair de BSY (até 10s)
- ✅ Não-fatal (sistema continua sem disco)
- ✅ Timeout reduzido para QEMU
- ✅ Logs detalhados para diagnóstico
- ✅ DMA buffers dinâmicos

### drivers/usb/usb.c (atualizado)
- ✅ Scan de todos os buses PCI
- ✅ Port routing para chipsets Intel (XUSB2PR/USB3PSSEN)
- ✅ Fallback xHCI → EHCI
- ✅ Detecção de HID mouse/teclado

### kernel/src/pci.c (atualizado)
- ✅ Scan de slots 0-31, funções 0-7
- ✅ Detecção de multifunction
- ✅ Detecção de bridges PCI-to-PCI
- ✅ Varredura de barramentos secundários
- ✅ Log detalhado de cada dispositivo
- ✅ Resumo por classe (USB, AHCI, GPU, NET, AUDIO)

---

## 9. Próximos Passos para Hardware Real

### Prioridade 1 - Testar no hardware real
- Gravar `full-now.img` no SSD/USB
- Verificar serial log para detecção PCI
- Verificar se AHCI detecta o disco
- Verificar se USB detecta o mouse

### Prioridade 2 - Adicionar quirks específicos
- Adicionar `ahci_quirk_t` para Intel ICH, AMD SB, VIA
- Ignorar SERR_INTERNAL para AMD SB600/700/800
- Desabilitar 64-bit DMA para chipsets antigos

### Prioridade 3 - Melhorar robustez
- Adicionar retry de comandos AHCI
- Adicionar timeout configurável por dispositivo
- Adicionar detecção de hotplug

### Prioridade 4 - Drivers adicionais
- Áudio (HDA/Intel, VIA, etc.)
- Rede (Realtek, Intel, etc.)

---

## 10. Referências

- Intel AHCI Specification 1.3.1
- Intel ICH7/ICH8/ICH9 Datasheets
- AMD SB700/SB800 Register Reference Guide
- Linux Kernel: drivers/ata/ahci.c
- Linux Kernel: drivers/usb/host/xhci-pci.c
- OSDev.org: AHCI, PCI, USB forums
- ata.wiki.kernel.org: Hardware feature matrix
