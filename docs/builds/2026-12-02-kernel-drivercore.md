# Build 2026-12-02 — kernel + driver-core + `.mod` + app `log` + tela de erro

## Artefato
- `build/kernel.elf` (235.648 bytes), `build/trixieos.iso`.
- `full2.img` na pasta do projeto.
- Build local; **não é repositório git**; sem commit/tag.

## O que mudou no código (nesta conversa; só estado atual dos arquivos)
- **xHCI:** `EP0` **revertido a ring global**; `xhci scratchpad`; original event handling; sem event-router; `EP0-por-slot` testado e revertido.
- **EHCI:** 64-bit qTD/QH; BIOS handoff; reset; `RW1C`; `PED`; 50/10ms; offsets; `IAAD`; MSC recover/retry; `CLEAR_HALT`; só EHCI, não xHCI.
- **AHCI:** não alterado neste ciclo; verificado vs `libahci.c`.
- **Mount:** `vfs_last_error`; `[BOOT ERROR] PARTICAO NAO MONTOU`; `cli;hlt`; **rescan `usb_poll`+`usb_auto_detect`+`vfs_auto_retry`+retry antes de travar**; `root=UUID`+fallback; ext2+ext3.
- **Apps:** `app_scan`; `.txpk`; built-in `log`; `Apps: N`; apps só se montar; app `log` em RAM; **mount-halt vence apps**.
- **Driver model:** `driver_init`,`driver_register`,`pci_probe_all`,`pci_match`; `.mod` `module_init`,`module_load_path`,`module_load_all`,`MOD_MAGIC`,`checksum`,`init`; **não Linux completo**.
- **GRUB:** `grub-mkstandalone`; `search`; `gfxterm`; `gfxmode`; `gfxpayload=keep`.
- **Imagem:** `full2.img` GPT ESP+ext3; `e2fsck` limpo; UUID `a7114745-3a18-48fc-9a6a-6bd696d7027b`; 6 `.txpk`; `/system`.

## Resultados QEMU (provados; `make`, `-m 1G -smp 2 -cpu qemu64`, OVMF, `q35`, `qemu-xhci`, `usb-mouse`, `usb-storage`/AHCI)
- `EnableSlot/AddressDevice cc=1`, `PED=1 PLS=0`, `usb_msc=sim`, `usbmsc0`, `sata0`.
- `EXT2/EXT3 montado`, `UUID match`, `usbmsc0`/`sata0`.
- `APP(txpk)` 6 + `log`, `Apps: 7 ok`.
- `HID mouse armed`, PS/2.
- `PARTICAO NAO MONTOU` + `erro=` + trava sem montar; **sem disco → trava**.
- `full2.img` boota standalone; `UUID match`; `Apps 7`; `FB`, `PSF2`; 800x600 em QEMU.
- `.mod` não testado (nenhum módulo real).
- `make` ok; `-Wparentheses`, `unused`, `boot_error`, RWX; (`boot_error` agora usado; ver atual).

## O que NÃO funcionou / não provado
- **Real-HW:** não validado. 
- **`EP0-por-slot` + event-filtering:** regrediu mouse; **revertido**. 
- **Mouse USB + PS/2 real-HW:** não provado. 
- **Icones/layout real-HW:** não provado; can't see image. 
- **sdb2 dirty:** `Structure needs cleaning`. 
- **SATA real-HW:** não reproduzido. 
- **AHCI `arquivos.txpk` ~LBA 2069622:** não reproduzido. 
- **`xHCI` MSC recovery, event-router, `.mod`, `.txpk`, UUID, AHCI order** ver app doc. 
- **Apagar/dd real:** `sudo` + `pkexec`; nenhuma senha informada é usada. 
- **full2 `full.img` temp apagado.**

## Como reproduzir
```
make && make iso
# QEMU usb-storage + usb-mouse + qemu-xhci + OVMF
# imagem full2.img
```
