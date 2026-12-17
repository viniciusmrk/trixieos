# ABI de módulos `.drv` (contrato attic) — para drivers de terceiros

Este documento é o contrato público para escrever um driver carregável do
TrixieOS sem tocar no kernel. O formato é o do "attic": um binário plano
base-0 com tabela de realocação (RTAB), empacotado por
`scripts/mk_drv.py`.

## 1. Formato do arquivo

Header de 64 bytes (little-endian):

| Offset | Campo | Valor |
|---|---|---|
| 0x00 | magic u32 | `0x4D4F4455` = "MODU" (U,D,O,M em LE) |
| 0x04 | version u32 | 1 |
| 0x08 | size u32 | tamanho total do arquivo |
| 0x0C | entry_offset u32 | offset de `module_entry` relativo ao corpo |
| 0x10 | exit_offset u32 | 0 (sem exit na v1) |
| 0x14 | deps_count u32 | número de realocações da RTAB |
| 0x18 | deps_offset u32 | offset da RTAB no arquivo |
| 0x1C | checksum u32 | CRC32 (polinômio 0xEDB88320) sobre `img[0x20..]` |
| 0x20 | name[32] | nome do módulo (ASCII, NUL-terminado) |

Depois do header:

- **corpo flat**: bytes dos segmentos `PT_LOAD` do ELF (base-0);
- **RTAB**: `"RTAB"` + `rel_count u32` + `mem_len u32` + pares
  `{off u64, add u64}`. O loader, com o corpo carregado em `dst`,
  aplica `*(dst + off) = dst + add` para cada par.

## 2. Regras de código do corpo

- ELF64 x86-64, `EXEC` estático, linkado com `-Ttext=0x0 --emit-relocs`.
- Código (`.text`) só pode ter realocações **relativas** (PC32/PLT32/
  GOTPCREL) — resolvidas no link. Ponteiros absolutos ficam em dados
  (`.data.rel.ro`/`.got`) e viram entradas da RTAB.
- Realocações absolutas de 32 bits em seção carregada são proibidas
  (o packer falha).
- Sem `libc`, sem syscalls: o módulo roda no contexto do kernel.
- Recomendado: Rust `#![no_std]` estático, `-C code-model=small -C lto=off`.
  Evite SSE/floats pesados no entry (o kernel usa FPU lazy).

## 3. Buffer de DMA e endereços físicos

O módulo é carregado na região de identidade do loader
(`MODULE_LOAD_ADDR 0x02000000`), então **VA == físico** para o corpo
(estático e heap do módulo). Buffers de DMA estáticos no BSS do módulo
podem ser entregues diretamente ao hardware.

## 4. Entry point

```rust
#[no_mangle]
pub extern "C" fn module_entry(api: *const KernelApi) -> i32 { ... 0 }
```

`KernelApi` (`kernel_api_t`) é uma tabela de ponteiros de função, em
ordem fixa. **Evolução: só se adiciona campo no fim**; um módulo antigo
continua funcionando com kernel novo, e um módulo pode declarar apenas
um **prefixo** da tabela (lê só o que conhece). O último campo é a
versão (`abi_version`): trate como advisory e prefira sondar o que
existe.

| # | Campo | Assinatura |
|---|---|---|
| 0 | serial_puts | `fn(*const u8)` |
| 1 | kmalloc | `fn(u32) -> *mut u8` |
| 2 | kfree | `fn(*mut u8)` |
| 3 | pci_config_read | `fn(bus u8, slot u8, func u8, reg u32) -> u32` |
| 4 | pci_config_write | `fn(bus u8, slot u8, func u8, reg u32, v u32)` |
| 5 | memcpy | `fn(dst, src, n u32)` |
| 6 | memset | `fn(dst, c u8, n u32)` |
| 7 | memcmp | `fn(a, b, n u32) -> u32` |
| 8 | strlen | `fn(*const u8) -> u32` |
| 9 | strcmp | `fn(a, b) -> u32` |
| 10 | pit_ticks | `fn() -> u64` |
| 11 | mmio_map | `fn(phys u64, size u32) -> *mut u32` (identidade) |
| 12 | mmio_unmap | `fn(*mut u32, size u32)` |
| 13 | igpu_register | `fn(*const IgpuExports)` |
| 14 | igpu_report_blt | `fn(ok i32)` |
| 15 | net_register | `fn(*const NetExports)` |
| 16 | abi_version | `usize` (valor; 2 = tabela atual) |

## 5. Registro por subsistema

O módulo não chama o driver core diretamente: ele se registra no
subsistema via `api-><subsistema>_register(&tabela)`. O shim do
subsistema cria a entrada de driver e sonda o barramento PCI.

### Rede (`net_register`) — NIC

```c
typedef struct {
    int  (*init)(uint8_t bus, uint8_t slot, uint8_t func); // 0 ok
    int  (*send)(const void *buf, uint32_t len);           // 0 ok
    int  (*recv_poll)(void *dst, uint32_t maxlen);         // len | -1
    int  (*link)(void);                                   // 1 up
    void (*mac)(uint8_t out[6]);
    uint64_t vendor;   // ID PCI (0 = curinga)
    uint64_t device;
    uint64_t version;  // 1 = versao atual; o shim recusa != 1
} net_exports_t;
```

A pilha TCP/IP do kernel usa o driver ativo através dessa tabela
(Ethernet II: o driver entrega/recebe o frame completo, sem FCS).

### GPU (`igpu_register`)

Tabela de display/blitter documentada em `kernel/rust/kbase/src/igpu_shim.rs`
(usada pelo miniport Intel; um driver de terceiro pode expor só o que
implementa, zeros no resto).

## 6. Instalação

- Arquivo em `/system/driver/<subsistema>/<nome>.drv`, onde
  `<subsistema>` ∈ `gpu`, `net`, `audio`, `block`, `usb`, `input`
  (senão `other`).
- O boot varre os diretórios, carrega cada `.drv` e injeta o
  `kernel_api_t`.
- Sem depender de fonte do kernel: o driver é só o arquivo `.drv`.

## 7. Modelo Windows (WDM/NDIS)

O desenho segue o modelo do Windows: o kernel é o núcleo de I/O (driver
objects, registro por match de hardware) e cada classe tem uma
interface de miniport estável e versionada:
- rede  -> NDIS-like (`net_exports_t`)
- vídeo -> display miniport (`igpu_exports_t`), com a API pública
  (IronGFX) do lado userspace, como dxgkrnl/UMD.

Um driver de terceiro escreve contra essas interfaces, não contra
símbolos internos do kernel; a versão da tabela é negociada e tabelas
de versões desconhecidas são recusadas em vez de interpretadas errado.

## 8. SDK

`sdk/drv-example/` tem um driver de terceiro mínimo (Rust, no_std)
com `build.sh` que compila, linka base-0 e empacota com `mk_drv.py`.
