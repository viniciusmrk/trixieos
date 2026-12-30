# Formato de executáveis `.txe` (Trixie Executable) — Desenho v1

Documento de desenho aprovado para o formato binário próprio de aplicativos de
usuário do TrixieOS (`.txe`). Cobre layout de arquivo, algoritmo do loader em
kernel, contrato de runtime, pipeline de build, migração a partir do ELF64,
aposentadoria do ELF, tickets e limites do que o formato resolve.

Base do levantamento: leitura integral de `elfexec.rs`, `module.rs`, `vmm.rs`,
`pmm.rs`, `sched.rs`, `syscall.rs`, `idt.rs`, `kmain.rs`, `mk_drv.py`, `mk-txpk.py`,
`Makefile`, `scripts/build-disk.sh`, `.cargo/config.toml`/`Cargo.toml` de
`user/rust`, `ironui/src/rt0.rs`, `ironui/src/heap.rs` e inspeção (`readelf` e
parser Python somente-leitura) dos **15 ELFs release** já buildados em
`user/rust/*/target/x86_64-unknown-none/release/`.

## Sumário

- [1. Decisões v1 registradas](#1-decisões-v1-registradas)
- [2. Estado atual e dores verificadas](#2-estado-atual-e-dores-verificadas)
  - [2.1 Binários, link e runtime hoje](#21-binários-link-e-runtime-hoje)
  - [2.2 Problemas concretos no caminho ELF/spawn atual](#22-problemas-concretos-no-caminho-elfspawn-atual)
- [3. Formato do arquivo e header de 128 bytes](#3-formato-do-arquivo-e-header-de-128-bytes)
  - [3.1 Layout do arquivo](#31-layout-do-arquivo)
  - [3.2 Tabela campo a campo](#32-tabela-campo-a-campo)
  - [3.3 Struct Rust de referência e tamanho](#33-struct-rust-de-referência-e-tamanho)
  - [3.4 Bits de `flags` e regra anti-escalonamento](#34-bits-de-flags-e-regra-anti-escalonamento)
  - [3.5 Campos consumidos pelo loader vs por UI/spawn](#35-campos-consumidos-pelo-loader-vs-por-uispawn)
- [4. Algoritmo do loader no kernel (`txeexec.rs`)](#4-algoritmo-do-loader-no-kernel-txeexecrs)
  - [4.1 Módulo, interface e cleanup por guarda RAII](#41-módulo-interface-e-cleanup-por-guarda-raii)
  - [4.2 Passo a passo do algoritmo](#42-passo-a-passo-do-algoritmo)
  - [4.3 Integração com `sched_spawn_user` e `proc_exec_tid`](#43-integração-com-sched_spawn_user-e-proc_exec_tid)
  - [4.4 Quantificação: o que morre de complexidade](#44-quantificação-o-que-morre-de-complexidade)
- [5. Contrato com o runtime (stack inicial e `rt0`)](#5-contrato-com-o-runtime-stack-inicial-e-rt0)
- [6. Pipeline de build (`scripts/mk_txe.py` e sidecar)](#6-pipeline-de-build-scriptsmk_txepy-e-sidecar)
  - [6.1 Estratégia: wrap de `PT_LOAD` estilo `mk_drv.py` (sem RTAB)](#61-estratégia-wrap-de-pt_load-estilo-mk_drvpy-sem-rtab)
  - [6.2 Algoritmo e derivação de campos do `mk_txe.py`](#62-algoritmo-e-derivação-de-campos-do-mk_txepy)
  - [6.3 Tamanhos reais medidos](#63-tamanhos-reais-medidos)
  - [6.4 Encaixe em `build-disk.sh` (e por que Makefile não muda)](#64-encaixe-em-build-disksh-e-por-que-makefile-não-muda)
  - [6.5 Símbolos, `objdump`/`readelf` e sidecar `build/debug/`](#65-símbolos-objdumpreadelf-e-sidecar-builddebug)
  - [6.6 Alternativa futura com linker script (fora da v1 inicial)](#66-alternativa-futura-com-linker-script-fora-da-v1-inicial)
- [7. Migração para `.txe` e aposentadoria do ELF](#7-migração-para-txe-e-aposentadoria-do-elf)
  - [7.1 Loader duplo por magic](#71-loader-duplo-por-magic)
  - [7.2 Lista completa de referências de path afetadas](#72-lista-completa-de-referências-de-path-afetadas)
  - [7.3 Ordem de migração (waves)](#73-ordem-de-migração-waves)
  - [7.4 Critérios objetivos de aposentadoria do ELF](#74-critérios-objetivos-de-aposentadoria-do-elf)
  - [7.5 Riscos da transição e mitigação](#75-riscos-da-transição-e-mitigação)
- [8. Tickets e estimativas (T1–T5)](#8-tickets-e-estimativas-t1t5)
  - [8.1 Escala P/M/G e tickets de infraestrutura](#81-escala-pmg-e-tickets-de-infraestrutura)
  - [8.2 Tamanho da migração por app](#82-tamanho-da-migração-por-app)
  - [8.3 Esforço total esperado](#83-esforço-total-esperado)
- [9. O que o formato `.txe` NÃO resolve](#9-o-que-o-formato-txe-não-resolve)

---

## 1. Decisões v1 registradas

Estas decisões fecham o desenho v1 do `.txe` (originais do apêndice do desenho
aprovado):

1. **Base de carga fixa `0x1000000` (16 MiB), non-PIE, sem RTAB/realocações em
   runtime.** Apps têm PML4 própria por processo (`vmm_new_user_pml4`), então todas
   as instâncias podem usar a mesma VA base sem conflito. O campo `load_base`
   permanece no header para futura evolução sem mudar layout, mas a política v1
   exige `load_base == 0x0100_0000`. Não há ASLR nem linkagem dinâmica na v1.
2. **Janela de VA da imagem em v1: `[16 MiB, 240 MiB)`**, ou seja:
   - `load_base == 0x0100_0000` (16 MiB);
   - `mem_size = image_size + bss_size` (múltiplo de 4096) e
     `load_base + mem_size <= 0x0F00_0000` (240 MiB).
   - **Por que 240 MiB e não 64 MiB:** `web` tem BSS que estende o `mem_size` até o
     fim de VA `0x83d6000` (~131,8 MiB) — uma janela terminando em 64 MiB
     rejeitaria `web`. O teto de `0x0F00_0000` (240 MiB) fica 16 MiB **abaixo** de
     `FX_ARENA_VA = 0x1000_0000` (256 MiB), que é a faixa excluída de liberação de
     folhas por `vmm_release_user_pml4` (`vmm.rs:380-384`), permitindo cleanup
     total em erro e mantendo a imagem abaixo da arena IronGFX.
   - Com BSS **eager** mapeado, `vmm_map_anon` (que pula páginas presentes em
     `[64 MiB, 256 MiB)`) preserva o comportamento que `web` já tem hoje.
3. **BSS eager em v1, mapeado em lotes via `vmm_map_range_in` existente**, sem
   leitura de disco e sem ranges de `demand_bss` (`bss_n = 0` passado a
   `sched_spawn_user` no caminho `.txe`). Não muda política de `mmap` nem de
   `sched_user_demand_grow` para BSS. Lazy BSS real fica fora da v1 (ver seção 9).
4. **Stack inicial inalterada e `rt0` com 0 linhas de código alteradas:**
   `[RSP]=0` sentinela, `argc` em `[RSP+8]`, `argv[]`, `NULL`, `NULL`, strings
   acima do RSP inicial, montadas em `proc_exec_tid` exatamente como hoje.
5. **`checksum` no offset `0x3C` cobrindo `img[0..0x3C] ++ img[0x40..]`** (todo o
   arquivo exceto os próprios 4 bytes do checksum) e tabela CRC32 `const` em Rust
   (evitando `static mut` inicializada lazy sem lock como `module.rs:255-267`).
6. **Header fixo de 128 bytes (`header_size == 128`), magic `b"TXE\0"`,
   `version = 1`**, `reserved[32]` exigido **todo zero** pelo loader v1 e bits de
   `flags` desconhecidos rejeitados (`flags & !TXE_FLAGS_KNOWN == 0`).
7. **Sem dados de header mapeados em usuário:** o byte 0 mapeado em `load_base` é o
   primeiro byte do **corpo** flat (offset de arquivo `header_size`), não o header.
8. **Migração por magic de conteúdo, nunca por extensão:** o kernel decide o
   loader pelos primeiros 4 bytes do arquivo (`b"TXE\0"` vs `\x7fELF`); `.txe` é a
   extensão convencional adotada no rootfs e no empacotamento.

---

## 2. Estado atual e dores verificadas

### 2.1 Binários, link e runtime hoje

- **15 binários Rust `no_std`** buildados em `scripts/build-disk.sh`:
  - 9 em `/aplicativos/<App>/bin/<nome>` via `build_app_rs`: `arquivos` (`:57`),
    `calculadora` (`:58`), `editor` (`:59`, em `Bloco de Notas/bin/editor`),
    `terminal` (`:60`), `monitor` (`:61`), `instalador` (`:62`), `configuracoes`
    (`:65`), `player` (`:66`) e `web` (`:96`).
  - 1 serviço em `/system/...` também via `build_app_rs`: `dhcp-client` (`:85`, para
    `$STAGE/system/txserver/bin/dhcp-client`).
  - 5 blocos inline de `cargo build` + `cp` em `/system/...`: `txserver` (`:69-71`),
    `trixiesell` (`:77-79`), `logsvc` (`:81-83`), `gputest` (`:87-89`) e `nettest`
    (`:91-93`).
  - `build_app_rs` (`build-disk.sh:51-56`) roda
    `cargo build --release --target x86_64-unknown-none` dentro de
    `user/rust/$1` e copia `target/x86_64-unknown-none/release/$2` para `$3`.
- **Flags de link (15/15 crates):** cada crate tem
  `user/rust/<crate>/.cargo/config.toml` com:
  `rustflags = ["-C", "relocation-model=static", "-C", "link-arg=--image-base=0x1000000"]`.
  Os comentários em `trixiesell/.cargo/config.toml` e `logsvc/.cargo/config.toml`
  registram a dor: sem `relocation-model=static`, cargo linka static-PIE
  (`.rela.dyn` + GOT) e o loader do kernel **não aplica realocações**, deixando
  ponteiros corrompidos (`#GP rip=0x02`).
- **Formato ELF medido (15/15):** `ET_EXEC` (`e_type = 2`), `PT_LOAD` disjuntos em
  páginas de 4 KiB (3 ou 4 `PT_LOAD`; lld separa `.rodata` R, `.text` RX e `.got` /
  `.data` / `.bss` RW), base `0x1000000`. Todos os 15 têm segmentos não-`PF_W`
  antes dos `PF_W` e `e_entry` dentro da faixa executável.
- **Seções e símbolos:** os ELFs release têm apenas `.rodata`, `.text`, `.got`
  (24–64 B, `PF_W`), `.relro_padding` (`NOBITS`), `.data`, `.bss`, `.comment`,
  `.shstrtab` (+ NULL). **Nenhum tem `.symtab` nem `.debug_*`** (14 manifests com
  `strip = true`; `trixiesell` também sem `.symtab` no `readelf -S`), nem
  `.eh_frame`.
- **BSS grande e eager:** `web` tem `PT_LOAD` RW com `filesz = 0x24c6c` (~150 KiB)
  e `memsz = 0x73a2961` (~115,5 MiB de BSS), terminando em VA `0x83d6000`
  (~131,8 MiB). `txserver` tem 27,3 MiB de BSS e `player` 5,02 MiB. `elfexec.rs`
  mapeia todo `seg_start..seg_end` eager (`:231-253`), chamando `vmm_map_page_in`
  por página — cada chamada faz `invlpg` + `smp_tlb_shootdown()` (`vmm.rs:195-201`),
  ou seja **~29,6 mil IPIs de shootdown por exec de `web`**.
- **Entry points e uso da stack inicial:**
  - 10 apps usam `ironui::entry!` (gera `_start` naked chamando `__rt0_boot`):
    `arquivos`, `calculadora`, `configuracoes`, `editor`, `gputest`, `instalador`,
    `monitor`, `player`, `terminal`, `web`.
  - 5 têm `_start` próprio que **não lê stack nem registradores de entrada**:
    `txserver` (`user/rust/txserver/src/main.rs:609`), `trixiesell`
    (`trixiesell/src/main.rs:921`), `logsvc` (`logsvc/src/main.rs:114`), `nettest`
    (`nettest/src/main.rs:144`), `dhcpclient` (`dhcpclient/src/main.rs:442`).
  - Logo apenas `ironui/src/rt0.rs` (`init_from_stack`, `:91-112`) lê
    `argc`/`argv` da stack inicial hoje.
- **Heap:** `ironui::heap::SbrkAlloc` (global allocator de 10 apps) e `SimpleAlloc`
  do `player` (`player/src/main.rs:17-31`) descobrem o `brk` atual via `sbrk(0)`
  (`sc(48, 0, ...)`, em `ironui/src/heap.rs:82` e `player/src/main.rs:22`) — não
  assumem `0x40000000` hardcoded em userspace. O kernel fixa `0x4000_0000` em
  `sched.rs:2065` e `sched.rs:3262`.
- **Drivers `.drv` (contraste de experiência):** `.drv` usa header de 64 B
  (`module.h:20-30`, magic `MODU` `0x4D4F4455`), CRC32 sobre `img[0x20..]`
  (`module.rs:338`) e corpo base-0 com **RTAB** de pares `{off, add}` porque
  `module.rs` carrega cada driver em um bump address de identidade diferente do
  link base (`MODULE_LOAD_ADDR = 0x02000000`, `module.rs:17, 279-288, 392,
  406-416`). Exige `code-model=small` e `lto=off` (`Makefile:169`), link com
  `--emit-relocs` (`Makefile:172`) e rejeita relocs absolutos de 32 bits
  (`mk_drv.py:39, 173-177`). Em `.drv`, `mem_len` nem está no header principal:
  viaja no cabeçalho da RTAB (`mk_drv.py:195`, lido em `module.rs:369`), e o CRC
  `img[0x20..]` **não cobre** `magic`, `version`, `size`, `entry_offset` e
  `deps_offset`.

### 2.2 Problemas concretos no caminho ELF/spawn atual

Referências exatas usadas para justificar os campos do `.txe`:

- **Validações ausentes no ELF (`elfexec.rs`):**
  - `e_type` existe no struct (`:35`) mas **nunca é verificado** — `ET_DYN`
    (static-PIE) com `.rela.dyn` não aplicado é carregado e executado. `e_version`
    (`:37`), `p_paddr` (`:56`) e `p_align` (`:59`) também não são lidos.
  - `PF_X` é explicitamente descartado (`let _ = PF_X;`, `:222`) e `entry_ok`
    (`:215-217`) aceita `entry` dentro de qualquer `PT_LOAD`, inclusive segmento
    `PF_W` de dados/BSS sem `PF_X` (basta `entry >= 0x1000`, checado em `:142`).
  - `FLAG_NX` nunca é posto em segmentos de dados/rodata (`:218-221` só aplica
    `PF_W` → `FLAG_WRITE`); só a stack recebe `FLAG_NX` (`:299`).
  - `user_limit = 0x0000_7fff_ffff_ffff` (`:163`, ~128 TiB) para `seg_vend` (`:201`),
    inconsistente com o modelo de usuário abaixo de 2 GiB (`stack_top =
    0x8000_0000` em `:286`, `USER_MAX = 0x8000_0000` em `vmm.rs:661`, `heap_limit =
    0x7F80_0000` em `sched.rs:3263`). Não há check contra sobreposição de
    segmentos com stack, heap, mmap (`[64 MiB, 256 MiB)`, `vmm.rs:658`) ou arena
    IronGFX (`[0x10000000, 0x40000000)`).
  - **Sobreposição de página entre `PT_LOAD`:** cada segmento aloca páginas novas e
    chama `vmm_map_page_in` (`elfexec.rs:231-253`), que sobrescreve a PTE sem
    checar (`pt.add(pt_i).write(...)`, `vmm.rs:189`). Se dois `PT_LOAD` partilharem
    uma página 4 KiB, o segundo zera/apaga o trecho do primeiro naquela página (e
    vaza o frame antigo). Hoje os 15 ELFs têm páginas disjuntas por layout do lld
    (ex.: `arquivos` L1 termina em `0x10020fe` e L2 começa em `0x1003100` — só
    `0x102` bytes de folga até dividirem página), não por verificação do loader.
  - **Bug de cursor `off` em `pa == 0` (`elfexec.rs:259-277`):** quando
    `vmm_virt_to_phys_in` devolve `0` (página ausente após `seg_fail`), o código faz
    `off += 0x1000` (`:264`) sem compensar o desalinhamento inicial de `p_vaddr`.
    Se a 1ª página de um segmento com `p_vaddr & 0xFFF != 0` faltou, as páginas
    seguintes copiam `chunk = 0x1000 - (va & 0xFFF)` no deslocamento errado dentro
    da página, corrompendo dados nos frames existentes.
  - **Load parcial não falha:** em OOM de PMM ou falha de `vmm_map_page_in`,
    `seg_fail` apenas quebra o loop de páginas (`:230, 240-241, 249-250, 256-258`) e
    **o processo é spawnado mesmo assim** com páginas faltando.
  - **BSS "demand" inócuo:** o cabeçalho do arquivo (`elfexec.rs:2-3`) anuncia BSS
    sob demanda e pilha crescendo até 4 MB, mas todo o BSS é mapeado eager
    (`:231-253`); `bss_ranges` (`:223-228`, limitado a **16** entradas) só é usado
    por `sched_user_demand_grow` quando a página não está presente — o que só
    ocorre após falha parcial de alocação.
  - **Alocação de arquivo inteiro no heap de kernel:** `kmalloc(st.size)` (`:86`,
    com teto arbitrário de 32 MiB em `:83` que não mede BSS) e `memset` redundante
    de páginas já zeradas por `alloc_page_rust` (`pmm.rs:376` vs `elfexec.rs:243, 294`).
  - **Vazamentos em erro:**
    - `!entry_ok` (`elfexec.rs:279-285`) e falha de página de stack (`:289-293`)
      retornam `-1` sem liberar `pml4` nem frames mapeados. O comentário em `:282`
      diz `"sem free dedicado exposto"`, mas `vmm::vmm_release_user_pml4` existe e
      é `pub extern "C"` em `vmm.rs:353`.
    - `proc_exec_tid` (`syscall.rs:1013-1016`) também vaza `pml4` quando
      `sched_spawn_user` falha.
  - **FFI verboso:** 6 parâmetros de entrada/saída (`elfexec.rs:63-70`), passando
    `bss_ranges: [[u64; 2]; 16]` na stack de kernel (`syscall.rs:942`, 256 B) com
    cast `as *const u64` para `sched_spawn_user` (`syscall.rs:1012`).
- **Acoplamento de UI/spawn fora do formato:**
  - `GFX_SERVER_TID` (servidor gráfico) é definido exclusivamente por comparação de
    `path` com `b"/system/txserver/bin/txserver\0"` em `proc_exec_tid`
    (`syscall.rs:1022-1035`, 14 linhas — único chamador de
    `syscall_set_gfx_server_tid` é `:1033`). Se `txserver` for renomeado para
    `.txe` sem tratar isso, o compositor sobe sem `GFX_SERVER_TID` e syscalls
    gateadas por ele falham (`syscall.rs:2683-2684, 2762-2763, 3588, 3864` etc.).
  - Geometria da syscall 47 (`launch_gui`) hardcoded: `ww = clamp(sw-160, 480, 900)`,
    `wh = clamp(sh-180, 340, 620)` (`syscall.rs:1950-1964`) e hack de título
    contendo `"calc"` (scan em `:1965-1978`) forçando `ww=340, wh=480`
    (`:1979-1982`). Cliente é `(wx+1, wy+34, ww-2, wh-35)` (`:1985`).
  - Apps GUI lançados sem janela (syscall 46 / `proc_exec`) caem no fallback de
    desktop de `fx_init` (`user/rust/irongfx/src/lib.rs:700-703`, `kind=1`) e fazem
    **self-respawn via syscall 47 + `sys_exit()`** com path hardcoded: `gputest`
    (`gputest/src/main.rs:286-300`), `web` (`web/src/main.rs:5242-5251`) e
    `terminal` (`terminal/src/main.rs:2390-2406`).
  - Apps leem o tamanho da área de trabalho dinamicamente: `sys_fb_info` (syscall
    10) consulta `win_current()` e devolve `(*wn).w`/`(*wn).h` se houver janela, ou
    as dimensões da **tela inteira** (`irongfx_width()`/`irongfx_height()`) se não
    houver (`syscall.rs:1182-1199`); ex. `calculadora/src/main.rs:206-214` calcula o
    layout dos botões a partir de `fb.w`/`fb.h`. Também usam `fx_init` →
    `sys_fx_map` (`user/rust/irongfx/src/lib.rs:672-673`, dimensões do winbuf).
  - Janela da syscall 47 é associada ao `tid` **depois** do spawn
    (`syscall_win_register(-1, ...)` em `syscall.rs:1995`, `proc_exec_tid` em
    `:2006`, `win_attach_slot` só em `:2024-2031`), enquanto `sched_spawn_user` já
    marcou `TASK_READY` e fez `rq_push` em outra CPU (`sched.rs:2061, 2121-2124`).
    `win_current()` (`syscall.rs:551-569`) ainda depende do singleton global mutável
    `PENDING_WIN_SLOT` (`:558-565`), que pode ser reclamado por qualquer processo
    que chame `win_current()` (inclusive via syscall 10 `sys_fb_info`, `:1184`).
  - **Stdout/"console" hoje:** syscall 1 para processo ring3 apenas valida a
    string e escreve na serial global (`serial::swrite`, `syscall.rs:1141-1159`) —
    não existe console/PTY por processo.

---

## 3. Formato do arquivo e header de 128 bytes

### 3.1 Layout do arquivo

```text
offset 0                  offset 128 (header_size)          EOF
+-------------------------+---------------------------------+
| header fixo (128 bytes) | corpo flat: image_size bytes    |
| little-endian           | (file-backed, mapeado em        |
|                         | load_base; BSS NÃO está aqui)   |
+-------------------------+---------------------------------+
```

Invariantes de tamanho:
- `header_size == 128` em v1 (campo existe para evolução futura de header).
- `image_size` é múltiplo de `0x1000` (4 KiB), `image_size > 0`.
- Tamanho do arquivo obedece **exatamente** `st.size == header_size + image_size`
  (sem trailer, RTAB, phdrs, section headers ou seções de debug).
- `bss_size` conta os bytes adicionais de zero-fill em memória imediatamente após
  `load_base + image_size`:
  `mem_size = image_size + bss_size` (também múltiplo de `0x1000` na geração
  padrão do packer; loader v1 valida `mem_size & 0xFFF == 0`).
- O **header não é mapeado** em memória de usuário: `load_base + 0` é o byte 0 do
  corpo. Todos os ponteiros internos do app continuam válidos porque a linkagem
  foi feita para `load_base`.

Consequências:
- Como `flat` é montado zerado pelo packer e recebe somente `p_filesz` bytes de
  cada segmento do ELF linkado, gaps entre segmentos e caudas de BSS dentro da
  última página file-backed já são **zeros** dentro de `image_size`. Os bytes de
  `bss_size` após `image_size` são páginas inteiras adicionais zeradas.
- Por `image_size` ser múltiplo de 4096, **toda leitura de corpo do disco é de
  4096 bytes inteiros** — sem lógica de chunk parcial de última página.

### 3.2 Tabela campo a campo

Todos os inteiros são little-endian. Struct `#[repr(C, packed)]` (sem padding
implícito; todos os `u64` estão em offsets múltiplos de 8 de qualquer forma).

| Offset | Tam | Tipo | Campo | Regra v1 | Dor atual que elimina (arquivo:linha) |
|---|---|---|---|---|---|
| `0x00` | 4 | `[u8;4]` | `magic` | `b"TXE\0"` (bytes `54 58 45 00`; `u32` LE `0x0045_5854`) | Seleção por conteúdo no loader duplo sem depender de extensão (`elfexec.rs:96-103` checa `\x7fELF`; `module.rs:320` checa `MOD_MAGIC`). Não colide com ELF nem `MODU`. |
| `0x04` | 4 | `u32` | `version` | `1`; qualquer outro valor → erro | `elfexec` não checa `e_version` (`:37` declarado, nunca lido). Segue precedente `MOD_VERSION` (`.drv`, `module.h:7`, `module.rs:326-331`). |
| `0x08` | 4 | `u32` | `header_size` | `128` (loader v1 exige `== 128`; corpo lido a partir de `header_size` permite ampliar header no futuro) | Elimina localização/validação de tabela de phdrs (`e_phoff`, `e_phentsize`, overflow `e_phoff + e_phnum*56`, `elfexec.rs:104-140`). |
| `0x0C` | 4 | `u32` | `flags` | Bitmask (seção 3.4). Loader exige `flags & !TXE_FLAGS_KNOWN == 0` | Substitui hardcodes de path (`syscall.rs:1022-1035`), hack de título `"calc"` (`:1965-1982`) e intenção GUI/headless hoje implícita no tipo de launch e em self-respawns (`gputest:286-300`, `terminal:2390-2406`, `web:5242-5251`). |
| `0x10` | 8 | `u64` | `load_base` | Base VA de carga do corpo, múltipla de `0x1000`. **Política v1 exige `load_base == 0x0100_0000` (16 MiB)** | Elimina `p_vaddr` por segmento, congruência `p_vaddr ≡ p_offset (mod 0x1000)` (`elfexec.rs:188-192`), arredondamentos `seg_start`/`seg_end` (`:207-208`) e `user_limit` de 128 TiB (`:163, 201`). Base fixa por processo (PML4 própria) dispensa realocação. |
| `0x18` | 4 | `u32` | `entry_offset` | Offset de `_start` relativo a `load_base` (`entry = load_base + entry_offset`). Exige `entry_offset < rx_size` (implica `entry_offset >= 0` e faixa executável; `load_base >= 16 MiB` já garante `entry > 0x1000`) | Substitui `e_entry` absoluto (`elfexec.rs:38, 141-146`) e o check `entry_ok` em qualquer `PT_LOAD` (`:215-217, 279`), que aceita entry em segmento sem `PF_X` (`PF_X` ignorado em `:222`). |
| `0x1C` | 4 | `u32` | `image_size` | Bytes do corpo file-backed no arquivo, múltiplo de `0x1000` e `> 0`. Exige `st.size == header_size + image_size` | Elimina `p_filesz <= p_memsz` (`elfexec.rs:166`), bounds de `p_offset+p_filesz` (`:171-183`), `p_offset` vs `p_vaddr` e o cursor de cópia `off`/`chunk` (`:259-277`, incluindo o bug `off += 0x1000` de `:264`). Substitui teto arbitrário de arquivo de 32 MiB (`:83`) e `kmalloc(st.size)` (`:86`). Garante BSS começando em página nova. |
| `0x20` | 4 | `u32` | `bss_size` | Bytes adicionais de zero-fill logo após `image_size` (`mem_size = image_size + bss_size`). Não ocupa bytes no arquivo. Páginas vêm zeradas do PMM (`pmm.rs:376`). Em v1 deve ser múltiplo de `0x1000` (packer garante; `0` é válido) | Substitui `p_memsz - p_filesz` por segmento com cauda parcial de página (`elfexec.rs:209-228`), array limitado a 16 `bss_ranges` (`:223`, `syscall.rs:942`, `sched.rs:63-64`) e o falso caminho demand-BSS. Na v1 eager o loader mapeia `mem_size` contíguo com `bss_n = 0` (não popula `demand_bss`). |
| `0x24` | 4 | `u32` | `rx_size` | Tamanho do prefixo read+execute a partir de `load_base`, múltiplo de `0x1000`, com `0 < rx_size <= image_size` e `entry_offset < rx_size` | Hoje `PF_X` é ignorado (`elfexec.rs:222`), só `PF_W` controla `WRITE` (`:218-221`) e dados não recebem `FLAG_NX`. Permite mapear **uma única faixa R-X** `[0, rx_size)` (`PRESENT\|USER`, sem `WRITE`, sem `NX`) e **uma única faixa RW-NX** `[rx_size, mem_size)` (`PRESENT\|USER\|WRITE\|NX`). |
| `0x28` | 4 | `u32` | `stack_size` | Bytes de stack inicial mapeados eager em `[0x8000_0000 - stack_size, 0x8000_0000)`. Múltiplo de `0x1000`, `>= 64 KiB` (`0x10000`) e `<= 4 MiB` (`0x400000`) | Hoje `16 * 0x1000` (64 KiB) está hardcoded em `elfexec.rs:286-287` e também `16*4096` em `sched.rs:2067` (limite de crescimento 4 MiB em `sched.rs:3199`). Permite ao packer dar stack maior a apps específicos (ex.: `web` com parser JS recursivo) sem editar constante de kernel. |
| `0x2C` | 4 | `u32` | `heap_initial` | Bytes iniciais de heap a partir de `heap_base = 0x4000_0000` (fixo na política v1). Múltiplo de `0x1000` e `<= 64 MiB` (`0x0400_0000`); `initial_brk = 0x4000_0000 + heap_initial`. `0` = comportamento atual | `heap_brk` inicial é fixado em `0x4000_0000` em `sched.rs:2065` e `sched_sbrk` hardcoda `heap_base = 0x4000_0000` e `heap_limit = 0x7F80_0000` (`:3262-3263`). Declara `brk` inicial por app sem hardcode adicional; `SbrkAlloc` (`heap.rs:82`) e `SimpleAlloc` (`player:22`) já fazem `sbrk(0)` e funcionam sem alteração. |
| `0x30` | 2 | `u16` | `win_w` | Largura preferida da **área cliente** (`AppWin.w` / `cw` do winbuf), não da moldura externa. `0` = default atual do launcher | Substitui a fórmula fixa e o hack de título `"calc"` na syscall 47 (`syscall.rs:1950-1985`). Apps consultam tamanho dinamicamente (`sys_fb_info` syscall 10 → `(*wn).w` em `syscall.rs:1190-1192`, e `fx_init` `info.w/h` em `irongfx/src/lib.rs:672-673`). Com `win_w/win_h` de cliente: `cw = win_w`, `ch = win_h`, `ww = win_w + 2`, `wh = win_h + 35` (inverso de `syscall.rs:1985`). |
| `0x32` | 2 | `u16` | `win_h` | Altura preferida da área cliente (`AppWin.h` / `ch` do winbuf); `0` = default atual | Idem acima. Ex.: Calculadora hoje tem outer `340×480` (`:1980-1981`) → cliente `338×445` (`:1985`); `win_w=338, win_h=445` preserva a superfície atual e permite aposentar o hack `"calc"`. |
| `0x34` | 2 | `u16` | `win_min_w` | Largura mínima preferida de cliente para resize (`0` = sem mínimo declarado; v1 pode preencher `0`). Advisory | Metadado para política futura do compositor (hoje resize por bordas não consulta mínimos do app). Não afeta o mapeamento do loader. |
| `0x36` | 2 | `u16` | `win_min_h` | Altura mínima preferida de cliente (`0` = sem mínimo). Advisory | Idem acima. |
| `0x38` | 4 | `u32` | `abi_version` | Versão da ABI de syscalls esperada (`1` na v1). Tratamento **advisory** (mesmo padrão de `abi_version` em `module.rs:78, 250` e `docs/DRV-ABI.md`) | Syscalls hoje são números crus em `sc(...)` (ex.: `ironui/src/lib.rs:168`, `heap.rs:82`) sem identificação de ABI do binário. Campo advisory serve a diagnóstico sem gatear compatibilidade. |
| `0x3C` | 4 | `u32` | `checksum` | CRC32 IEEE (polinômio `0xEDB88320`, init `0xFFFFFFFF`, xor final `0xFFFFFFFF` — mesmo de `binascii.crc32` e `module.rs:258-277`) sobre `img[0..0x3C] ++ img[0x40..]` (arquivo inteiro exceto estes 4 bytes) | Corrige a cobertura parcial do `.drv` (`mk_drv.py:206` e `module.rs:338` hasheiam só `img[0x20..]`, deixando magic/version/size/entry/deps_offset sem CRC). Detecta build corrompido, truncamento, bit-flip e header adulterado antes de spawnar. Não é assinatura criptográfica. |
| `0x40` | 32 | `[u8;32]` | `name` | Nome curto ASCII/UTF-8 NUL-terminated (ex.: `"Calculadora"`), preenchido pelo packer | Hoje `Task.name` vem do basename de `path` (`sched.rs:2100-2114`) e o título de janela default do basename/título (`syscall.rs:1893-1917`). Dá nome estável para KLOG de load/erro (como `name` de `.drv` em `module.rs:433-451`) e título default. |
| `0x60` | 32 | `[u8;32]` | `reserved` | Todos zero na v1; **loader v1 exige todos zero** | Reserva espaço para extensões futuras sem alterar `header_size` (ex.: posição inicial `win_x/win_y`, hoje `wx=(sw-ww)/2, wy=52` hardcoded em `syscall.rs:1983-1984`; `stack_top`/`heap_base` customizados; flags2). |

**Regras de janela de endereços da imagem (política v1 — decisão 2):**
- `load_base == 0x0100_0000`.
- `mem_size = image_size.checked_add(bss_size)`, `mem_size != 0` e
  `mem_size & 0xFFF == 0`.
- `load_base.checked_add(mem_size)` **`<= 0x0F00_0000`** (240 MiB) — ou seja,
  imagem inteira dentro de `[16 MiB, 240 MiB)`.
- `rx_size != 0`, `rx_size & 0xFFF == 0`, `rx_size <= image_size`.
- Justificativa das faixas:
  - A imagem inteira termina abaixo de `0x1000_0000` (256 MiB, início de
    `FX_ARENA_VA` mapeado em `syscall.rs:2515-2522` e `2732-2739`), então não
    colide com winbuf IronGFX e **nenhuma página da imagem cai na exclusão da
    arena FX de `vmm_release_user_pml4`** (`vmm.rs:380-384`).
  - Stack inicial ocupa `[stack_top - stack_size, 0x8000_0000)`, com
    `stack_size <= 4 MiB`, logo dentro de `[0x7FC0_0000, 0x8000_0000)` (a parte
    mais alta de 4 MiB abaixo de `0x8000_0000`). O crescimento por fault também
    é limitado a 4 MiB abaixo de `stack_top_dyn` (`sched.rs:3199`), ficando
    acima de `0x7FC0_0000` (2044 MiB) — portanto **acima** de `heap_limit =
    0x7F80_0000` (2040 MiB), exatamente como já ocorre hoje. Imagem (`[16, 240)`
    MiB) e heap (`0x4000_0000`, 1024 MiB) nunca se sobrepõem à stack.

### 3.3 Struct Rust de referência e tamanho

Para uso futuro em `txeexec.rs` (exatamente os offsets da tabela):

```rust
#[repr(C, packed)]
pub struct TxeHeader {
    pub magic: [u8; 4],      // 0x00: b"TXE\0"
    pub version: u32,        // 0x04: 1
    pub header_size: u32,    // 0x08: 128
    pub flags: u32,          // 0x0C: TXE_FLAG_*
    pub load_base: u64,      // 0x10: 0x0100_0000 na política v1
    pub entry_offset: u32,   // 0x18: relativo a load_base
    pub image_size: u32,     // 0x1C: bytes file-backed no arquivo (múlt. 4096)
    pub bss_size: u32,       // 0x20: zero-fill após image_size (múlt. 4096)
    pub rx_size: u32,        // 0x24: prefixo R-X a partir de load_base (múlt. 4096)
    pub stack_size: u32,     // 0x28: stack inicial (64 KiB..4 MiB, múlt. 4096)
    pub heap_initial: u32,   // 0x2C: heap inicial acima de 0x4000_0000
    pub win_w: u16,          // 0x30: largura preferida da área cliente
    pub win_h: u16,          // 0x32: altura preferida da área cliente
    pub win_min_w: u16,      // 0x34: mínimo de cliente (advisory)
    pub win_min_h: u16,      // 0x36: mínimo de cliente (advisory)
    pub abi_version: u32,    // 0x38: ABI de syscalls (advisory)
    pub checksum: u32,       // 0x3C: CRC32 de img[0..0x3C] ++ img[0x40..]
    pub name: [u8; 32],      // 0x40: nome curto p/ log/título default
    pub reserved: [u8; 32],  // 0x60: todo zero em v1
}

const _: () = assert!(core::mem::size_of::<TxeHeader>() == 128);
```

Constantes de tamanho/auxiliares:
- `TXE_MAGIC: [u8; 4] = *b"TXE\0";`
- `TXE_VERSION: u32 = 1;`
- `TXE_HEADER_SIZE: usize = 128;`
- CRC32 `checksum` pode ser comparado/calculado lendo os campos do header por
  valor (cópia de campo `packed` é permitida; nunca tomar referência `&` a campo
  de struct `packed` — E0793).

### 3.4 Bits de `flags` e regra anti-escalonamento

`TXE_FLAGS_KNOWN` na v1 = bits 0..2 (`0x7`); bits de `3` a `31` devem ser `0`.

| Bit | Nome | Significado | Onde é consumido | Observações |
|---|---|---|---|---|
| `1 << 0` | `TXE_FLAG_GUI` | App espera janela IronGFX (winbuf própria); não deve cair em superfície de desktop/fullscreen (`kind=1`) | Metadado para launchers e política de spawn (syscall 46 / `proc_exec` / launcher podem decidir criar janela usando `win_w`/`win_h`/`name`) | Na v1 inicial, apps lançados pela syscall 47 continuam criando janela como hoje (já com geometria do header). Roteamento automático de syscall 46 → janela sem passar por `PENDING_WIN_SLOT` pertence ao ticket separado de janela (T5), não é pré-requisito da renomeação. |
| `1 << 1` | `TXE_FLAG_NO_WINDOW` (alias conceitual `CONSOLE`) | Serviço/CLI sem janela própria; launcher não deve criar janela automática | Política de spawn/launcher | Declaração de intenção/UX. **Não** cria PTY nem stdout isolado (hoje syscall 1 vai para serial global, `syscall.rs:1158`). |
| `1 << 2` | `TXE_FLAG_GFX_SERVER` | Identifica o servidor gráfico para `syscall_set_gfx_server_tid(tid)` | `proc_exec_tid` (substitui o `strcmp` com `/system/txserver/bin/txserver` de `syscall.rs:1022-1035` sob a regra abaixo) | Sujeito obrigatoriamente à regra anti-escalonamento abaixo. |

**Regra anti-escalonamento de `TXE_FLAG_GFX_SERVER` (obrigatória):**
`GFX_SERVER_TID` gateia syscalls privilegiadas do compositor (ex.:
`syscall.rs:1397, 2683-2684, 2762-2763, 3588, 3864` e 88/89/106 — comentário em
`syscall.rs:444`). Um `.txe` pode vir de pacote `.txpk` instalado pelo usuário
(`instalador`), logo um bit de header lido do disco **não pode** sozinho conferir
papel privilegiado. O kernel só chama `syscall_set_gfx_server_tid(tid)` quando:
- a flag `TXE_FLAG_GFX_SERVER` estiver presente **E**
- o lançamento vier do caminho confiável do kernel (`launch_graphics_server` em
  `kmain.rs:475-500` / chamador interno marcado como launch de boot do compositor)
  **ou**, como política mínima adicional de sistema de arquivos, `GFX_SERVER_TID`
  ainda for `0` e o `path` estiver sob `/system/`.

Nunca honrar `TXE_FLAG_GFX_SERVER` vindo de `/aplicativos/...`, `/usuario/...` ou
de pacote `.txpk` de usuário. Enquanto o ELF legado de `txserver` coexistir, o
fallback de path hardcoded (`syscall.rs:1022-1035`) pode continuar ativo apenas
para ELF até a aposentadoria.

### 3.5 Campos consumidos pelo loader vs por UI/spawn

- **Validados/usados por `txe_load_user` (memória e formato):**
  `magic`, `version`, `header_size`, `load_base`, `entry_offset`, `image_size`,
  `bss_size`, `rx_size`, `stack_size`, `checksum`, `reserved`.
- **Validados superficialmente e devolvidos em `TxeLoaded` para `proc_exec_tid` /
  launchers (política de UI/spawn):**
  `flags`, `heap_initial`, `win_w`, `win_h`, `win_min_w`, `win_min_h`, `abi_version`
  (ignorado ou só log), `name`.

Assim o mapeamento de memória tem responsabilidade única, e campos de janela/UI não
aumentam a complexidade de validação do loader.

---

## 4. Algoritmo do loader no kernel (`txeexec.rs`)

### 4.1 Módulo, interface e cleanup por guarda RAII

- Novo módulo `kernel/rust/kbase/src/txeexec.rs`, declarado em
  `kernel/rust/kbase/src/lib.rs` (junto a `mod elfexec;`, que fica em `lib.rs:56` e
  **não é alterado** durante a convivência).
- **Sem `kmalloc`/`kfree` de buffer do arquivo inteiro** e sem alocação de heap de
  kernel no caminho de carga: o header de 128 bytes é lido para um buffer local na
  kstack (`let mut hdr_buf = [0u8; 128];` — a kstack já comporta os 2 KiB de
  `abuf` usados hoje em syscalls 46/47, `syscall.rs:1832`), e as páginas do corpo
  são lidas do disco diretamente nos frames físicos via `vfs_read_at`.
- Escrita nos frames por endereço físico: igual a `elfexec.rs:262-275` (que grava
  `pa as *mut u8`) e `pmm.rs:376` (que zera `addr` devolvido por
  `alloc_page_rust`), usa-se o mapeamento de identidade do kernel sobre RAM
  física. Isso funciona independentemente do CR3 ativo — importante porque o
  `pml4` recém-criado **não está ativo em nenhuma CPU** até o spawn.
- **Primitiva de mapeamento em lote já existente:** `vmm::vmm_map_range_in(pml4,
  virt, phys_ptr, npages, flags)` (`vmm.rs:205-225`, `#[no_mangle] pub extern "C"`),
  que chama `map_page_in_raw` para as `npages` e faz **apenas um
  `smp_tlb_shootdown()` ao final da chamada** (com `invlpg` por página mapeada).
  Não exige editar `vmm.rs`.

Estruturas de interface propostas:

```rust
pub struct TxeLoaded {
    pub entry: u64,        // load_base + entry_offset
    pub pml4: u64,         // *mut u64 do novo espaço de endereçamento
    pub stack_top: u64,    // topo inicial (0x8000_0000; initial_rsp alinhado a 16)
    pub stack_size: u32,   // stack inicial mapeada (informação/ajuste futuro)
    pub heap_initial: u32, // bytes acima de 0x4000_0000 para o brk inicial
    pub flags: u32,
    pub win_w: u16,
    pub win_h: u16,
    pub win_min_w: u16,
    pub win_min_h: u16,
    pub name: [u8; 32],
}

/// Guarda RAII: enquanto a carga não termina com sucesso, qualquer retorno de
/// erro passa por Drop e libera o espaço de usuário inteiro.
struct Pml4Guard(*mut u64);

impl Drop for Pml4Guard {
    fn drop(&mut self) {
        unsafe { crate::vmm::vmm_release_user_pml4(self.0); }
    }
}
```

Assinatura sugerida do ponto de entrada interno (Rust puro, sem necessidade de
`extern "C"`): `pub fn txe_load_user(path: *const u8) -> Result<TxeLoaded, i32>`
(ou `path: &[u8]` se o caller preferir fatia; `proc_exec_tid` já tem `path`
validado para ring3 nos caminhos 46/47 e literal estático em `kmain`). Códigos de
erro negativos seguem o estilo interno do kernel (`-1` genérico ou `-EINVAL`/`-ENOMEM`
locais convertidos para `-1` em `proc_exec_tid`, que já devolve `-1`/`u64::MAX`
nas syscalls).

Por que `vmm_release_user_pml4` (`vmm.rs:353-397`) serve como cleanup único:
- Ela só desce em tabelas com `PRIV_BIT` (bit 52 — `pdpt`/`pd`/`pt` criados ou
  clonados sob `pml4[0]` pelo `vmm_new_user_pml4`/`ensure_table` com `cow=true`).
- Libera toda folha presente com `phys != va`, exceto VAs em
  `[0x1000_0000, 0x4000_0000)` (arena IronGFX, que fica intocada — `vmm.rs:380-387`),
  e libera as tabelas privadas `pt`/`pd`/`pdpt` e o próprio `pml4`.
- Para `.txe` v1:
  - Toda a imagem está em `[0x0100_0000, 0x0F00_0000)` (< 256 MiB), logo fora da
    exclusão da arena FX.
  - A stack inicial está em `[0x7FC0_0000, 0x8000_0000)` (`pml4_i = 0`,
    `pdpti = 1`, `pd_idx` em `510..511` — subconjunto da faixa `pd_idx`
    `508..511`, que cobre `[0x7F80_0000, 0x8000_0000)` e é clonada com
    `PRIV_BIT` por `vmm_new_user_pml4` em `vmm.rs:604-607`), logo também fora
    da arena FX.
  - É o mesmo cleanup usado hoje no encerramento normal de processos ELF em
    `sched_reap_zombies` (`sched.rs:228`) e `sched_waitpid` (`sched.rs:2796`).

### 4.2 Passo a passo do algoritmo

**Constantes locais:** `STACK_TOP: u64 = 0x8000_0000;`, `CHUNK_PAGES: usize = 64`
(`phys_buf: [u64; 64]` ocupa 512 B na stack — buffer reutilizado por faixa ou
alocado na stack do helper).

1. **Stat e leitura só do header (zero alocação):**
   - `ext2::vfs_stat(path, &mut st) != 0` → `Err(-1)`.
   - Exigir `(st.size as u64) >= 128` e `(st.size as u64) <= 64 * 1024 * 1024`
     (sanidade inicial de tamanho de arquivo).
   - `ext2::vfs_read_at(path, hdr_buf.as_mut_ptr(), 128, 0)` (`ext2.rs:1602`,
     função existente que lê a partir de offset) deve devolver exatamente `128`.
2. **Validação pura do header (prologo linear, antes de criar PML4):**
   - `h.magic == b"TXE\0"`, `h.version == 1`, `h.header_size as usize == 128`.
   - `st.size as u64 == h.header_size as u64 + h.image_size as u64`.
   - `h.flags & !TXE_FLAGS_KNOWN == 0` e todos os bytes de `h.reserved == 0`.
   - Política de endereços e limites:
     - `h.load_base == 0x0100_0000` (v1);
     - `h.image_size != 0 && h.image_size & 0xFFF == 0`;
     - `h.bss_size & 0xFFF == 0`;
     - `mem_size = h.image_size.checked_add(h.bss_size)` `Some(m)` com
       `m != 0 && m & 0xFFF == 0`;
     - `h.load_base.checked_add(m as u64)` `Some(end_va)` com
       `end_va <= 0x0F00_0000`;
     - `h.rx_size != 0 && h.rx_size & 0xFFF == 0 && h.rx_size <= h.image_size`;
     - `h.entry_offset < h.rx_size` (garante entry dentro da faixa R-X e
       `entry >= load_base >= 16 MiB`);
     - `h.stack_size & 0xFFF == 0 && h.stack_size >= 0x1_0000
       && h.stack_size <= 0x40_0000`;
     - `h.heap_initial & 0xFFF == 0 && h.heap_initial <= 0x0400_0000`
       (teto de 64 MiB de pré-reserva de `brk`, muito abaixo de `heap_limit`).
   - Pré-calcular `stack_top = 0x8000_0000`, `stack_bottom = stack_top - stack_size`.
3. **Criar PML4 e instalar a guarda:**
   - `let pml4 = vmm::vmm_new_user_pml4();` — se nulo, `Err(-1)`.
   - `let mut guard = Pml4Guard(pml4);` — a partir daqui **todo `return Err(...)`
     limpa automaticamente tudo o que já foi mapeado**, via `Drop` chamando
     `vmm_release_user_pml4(pml4)`. Nenhum `return` posterior precisa liberar
     manualmente páginas mapeadas.
4. **Inicializar CRC32 streaming com tabela `const` (sem `static mut`):**
   - Em Rust: `const fn build_crc_table() -> [u32; 256]` + `const CRC_TABLE: [u32; 256] =
     build_crc_table();` (eliminando a inicialização lazy em `static mut` sem lock
     de `module.rs:255-267`, que é data race em SMP) e helper puro
     `fn crc32_update(mut c: u32, data: *const u8, len: usize) -> u32` (~15 linhas,
     atualização pura do estado interno, sem XOR final por chamada — o XOR
     `0xFFFF_FFFF` só é aplicado ao final).
   - Começar `let mut crc_state: u32 = 0xFFFF_FFFF;` e atualizar sobre os bytes
     do header em sequência:
     `crc_state = crc32_update(crc_state, hdr_buf.as_ptr(), 0x3C);` e
     `crc_state = crc32_update(crc_state, hdr_buf.as_ptr().add(0x40), 128 - 0x40);`.
     (O campo `checksum` em `0x3C..0x40` é omitido — exatamente
     `img[0..0x3C] ++ img[0x40..]`, pois a leitura do corpo continua logo após
     `0x80` na sequência linear do arquivo.)
   - Nota de identidade física: `hdr_buf` está na kstack do kernel (identidade
     mapeada), lido normalmente.
5. **Helper único `map_span` para as 4 faixas (blocos de até 64 páginas):**
   Reutilizar um único helper que recebe `(pml4, va_start, total_pages, flags,
   file_off_opt, crc_state)` (onde `file_off_opt` já é o **offset de arquivo do
   início desta faixa** e `crc_state` é passado como `&mut u32` para acumular o
   CRC streaming sem copiar estado entre chamadas). Para cada bloco de
   `k <= 64` páginas, com `done` páginas já concluídas na faixa e
   `va = va_start + done*4096`:
   - Alocar `k` frames com `pmm::alloc_page_rust()` preenchendo `phys[i]`.
     Se algum `alloc` devolver nulo no índice `j`, liberar apenas os frames
     `phys[0..j]` deste mini-bloco ainda **não mapeados** (`pmm::free_page_rust`,
     ~4 linhas num único ponto do helper) e retornar `Err` — a guarda cuida de
     tudo o que foi mapeado nos blocos anteriores.
   - Mapear as `k` páginas de uma vez com
     `vmm::vmm_map_range_in(pml4, va, phys.as_ptr(), k as u32, flags)`.
     `vmm_map_range_in` pode retornar `-1` no meio do bloco (ex.: falha de OOM
     ao criar tabela intermediária em `ensure_table`/`map_page_in_raw`,
     `vmm.rs:166-181, 215-218`) sem informar quantas mapeou. Para não vazar os
     frames deste bloco que não chegaram a ser mapeados nem dar double-free nos
     que foram, o tratamento único do caminho frio de erro é:
     - para cada `i` em `0..k`, checar `vmm::vmm_virt_to_phys_in(pml4, va + i*4096)`:
       se for `0` (página não mapeada), chamar `pmm::free_page_rust(phys[i] as *mut u8)`;
       se for `!= 0` (já mapeada neste `pml4`), deixar para a guarda `Pml4Guard`;
     - retornar `Err(...)`. São ~5 linhas no caminho frio e não alteram nada em
       `vmm.rs`.
   - Se `file_off_opt == Some(faixa_off)` (faixa file-backed): para cada página
     `i` do bloco já mapeado:
     - `pa = phys[i]` (endereço físico recém-alocado — usa-se `phys[i]` direto,
       sem precisar de `vmm_virt_to_phys_in` por página);
     - `off_arq = faixa_off + (done + i) * 4096`;
     - `rd = ext2::vfs_read_at(path, pa as *mut u8, 4096, off_arq)`;
     - se `rd != 4096` → `return Err(...)` (a guarda libera todas as páginas já
       mapeadas, inclusive as deste bloco, pois mapeamos antes de ler);
     - `*crc_state = crc32_update(*crc_state, pa as *const u8, 4096)`.
   - Se `file_off_opt == None` (BSS e stack eager): não ler disco e não copiar
     nada — `alloc_page_rust` já zerou os frames (`pmm.rs:376`).
   - Avançar `done += k`.

6. **Chamadas de `map_span` (4 faixas contíguas, todas passando `&mut crc_state`):**
   (Na ordem do arquivo, as duas faixas file-backed RX e RW cobrem exatamente
   `[0, image_size)` em sequência sem buracos, então acumular o CRC sobre as
   páginas na ordem RX → RW é idêntico a hashear `img[0x40..0x80] ++ corpo`.)
   - **RX (`[0, rx_size)`):**
     `va_start = load_base`, `total_pages = rx_size / 4096`,
     `flags = vmm::FLAG_PRESENT | vmm::FLAG_USER` (sem `WRITE`, sem `NX`),
     `file_off_opt = Some(header_size as usize)`.
   - **RW-NX file-backed (`[rx_size, image_size)`):**
     `va_start = load_base + rx_size as u64`, `total_pages = (image_size - rx_size) / 4096`,
     `flags = FLAG_PRESENT | FLAG_USER | FLAG_WRITE | FLAG_NX`,
     `file_off_opt = Some(header_size + rx_size as usize)`.
   - **BSS eager (`[image_size, image_size + bss_size)`):**
     só se `bss_size > 0`: `va_start = load_base + image_size as u64`,
     `total_pages = bss_size / 4096`,
     `flags = FLAG_PRESENT | FLAG_USER | FLAG_WRITE | FLAG_NX`,
     `file_off_opt = None`.
   - **Stack inicial eager (`[stack_top - stack_size, stack_top)`):**
     `va_start = stack_bottom`, `total_pages = stack_size / 4096`,
     `flags = FLAG_PRESENT | FLAG_USER | FLAG_WRITE | FLAG_NX`,
     `file_off_opt = None`.
7. **Fechar CRC e transferir posse:**
   - `let crc = crc_state ^ 0xFFFF_FFFF;` — se `crc != h.checksum` → `return Err(...)` (o
     `Drop` da guarda desmonta e libera o PML4, todas as PT/PD/PDPT e todas as
     folhas mapeadas; **nada é spawnado**).
   - Preencher `TxeLoaded`:
     `entry = load_base + h.entry_offset as u64`, `pml4 = pml4 as u64`,
     `stack_top = stack_top` (e `proc_exec_tid` usará `stack_top & !0xF` como topo
     de empilhamento, igual ao `initial_rsp` de `elfexec.rs:306`), `stack_size`,
     `heap_initial`, `flags`, geometria e `name`.
   - `core::mem::forget(guard);` — desarma a guarda e transfere a posse do `pml4`
     para o chamador. Retornar `Ok(loaded)`.

**Ordem de escrita e CRC:** lemos cada página após mapeá-la no `pml4` que ainda não
está ativo em CPU alguma; a leitura usa o endereço físico `pa` (identidade do
kernel), portanto nem TLB de usuário precisa estar sincronizada para a escrita dos
dados — os shootdowns em lote de `vmm_map_range_in` são conservadores e seguros.

### 4.3 Integração com `sched_spawn_user` e `proc_exec_tid`

**Fato-chave do repo:** `sched_spawn_user` e `elf_load_user` têm **um único
chamador cada** (`grep` em todo o repo):
- `sched_spawn_user`: chamado só em `syscall.rs:1012` (declarado em
  `kernel/include/kernel/sched.h:56`, definido em `sched.rs:1977-2127` — 151
  linhas). Não há chamadores em C (`kernel/src/*.c`).
- `elf_load_user`: chamado só em `syscall.rs:947` (`kernel/include/kernel/elf.h:5`
  declara o símbolo C, sem chamadores em `kernel/src`).
- `proc_exec` C (`syscall.rs:1065-1067`, `kernel/include/kernel/syscall.h:23`) é
  chamado por `kmain.rs:479, 504, 512, 520, 527, 542` com `argv = null` — **mantém
  assinatura e retorno (`0` sucesso / `-1` erro)**.

Mudanças propostas:

1. **`sched_spawn_user` (`sched.rs` e `kernel/include/kernel/sched.h`):**
   - Adicionar **1 parâmetro trailing**: `heap_initial: u64` (em bytes, já
     validado como múltiplo de 4096 e limitado).
   - Em `sched.rs:2065`, trocar `(*t).heap_brk = 0x4000_0000;` por
     `(*t).heap_brk = 0x4000_0000u64 + heap_initial;`.
   - Para o caminho ELF legado, `proc_exec_tid` passa `0` (comportamento idêntico
     ao atual). Para `.txe`, passa `h.heap_initial as u64`.
   - `bss_flat`/`bss_n_in` continuam na assinatura durante a convivência: para
     `.txe`, passar `core::ptr::null()` e `0` (`bss_n = 0` pula o loop de cópia de
     `demand_bss` em `sched.rs:2068-2079`, deixando `demand_bss_n = 0` da linha
     2068). Ao aposentar ELF (seção 7.4), esses parâmetros e `demand_bss` são
     removidos de vez.
   - `stack_top_dyn`/`stack_dyn_bottom` (`sched.rs:2066-2067`):
     `stack_top_dyn = (user_rsp + 0xFFF) & !0xFFF` e
     `stack_dyn_bottom = stack_top_dyn - 16*4096`. Como `.txe` garante
     `stack_size >= 64 KiB` mapeado eager, todas as páginas entre
     `[stack_top - stack_size, stack_dyn_bottom)` já estão presentes (não geram
     fault), e o crescimento abaixo de `stack_dyn_bottom` via
     `sched_user_demand_grow` (`sched.rs:3198-3202`) funciona até o limite de
     `stack_top_dyn - 4 MiB`. Ou seja, **não exige mudança em `sched.rs:2066-2067`
     para v1** (ajuste fino para `stack_size` exato fica para limpeza futura).

2. **`proc_exec_tid` (`syscall.rs:937-1062`):**
   - **Dispatch por magic (antes de `elf_load_user`):** ler os primeiros 4 bytes
     do arquivo (ex.: `vfs_stat` + `vfs_read_at` de 4 bytes em offset 0):
     - `b"TXE\0"` → `txeexec::txe_load_user(path)`;
     - `\x7fELF` → `elfexec::elf_load_user(...)` (exatamente como hoje, com
       `bss_ranges` local usado apenas neste ramo ELF);
     - qualquer outro magic → log `"[KLOG] exec: formato desconhecido\n"` e
       retornar `-1` (sem alocar PML4).
   - Normalizar a saída dos dois ramos para variáveis comuns de `proc_exec_tid`
     (`entry`, `pml4`, `stack_top`, `bss_ranges_ptr`/`bss_n` — para `.txe`
     `bss_n = 0` — e metadados `.txe` opcionais: `flags`, `win_w`, `win_h`,
     `win_min_*`, `name`, `heap_initial`).
   - **Montagem de stack inalterada:** `push_user_qword`/`push_user_str`
     (`syscall.rs:916-935`) e o bloco de contrato RSP (`:964-1000`) continuam
     comuns e iguais para os dois formatos.
   - **Cleanup de `pml4` em falha pós-load (corrige vazamento já existente):**
     em `proc_exec_tid`, nos retornos de erro após o loader ter produzido `pml4`
     (hoje `:1013-1016` quando `sched_spawn_user` retorna `tid < 0`, e o caminho
     de falha do ELF em `:956-959` quando o loader devolve `pml4 != 0`), chamar
     `vmm::vmm_release_user_pml4(pml4 as *mut u64)` antes de retornar `-1` —
     se `pml4 != 0`. Isso protege tanto ELF quanto `.txe`.
   - **`GFX_SERVER_TID`:** para `.txe` com `TXE_FLAG_GFX_SERVER` presente e
     **política anti-escalonamento da seção 3.4 satisfeita**, chamar
     `syscall_set_gfx_server_tid(tid)` no lugar do `strcmp` de path. Manter o
     bloco `srv_path` de `syscall.rs:1022-1035` apenas como fallback do ELF
     legado enquanto `txserver` não migrar, e apagá-lo na aposentadoria do ELF.

---

## 4.4 Quantificação: o que morre de complexidade

Contagens exatas medidas em `kernel/rust/kbase/src/elfexec.rs` (`wc -l` e `grep -c`):

| Métrica | `elfexec.rs` atual | `txeexec.rs` (`.txe` v1) estimado | O que muda |
|---|---|---|---|
| Linhas totais do módulo | **319** | **~230–260** (inclui `TxeHeader` ~22 linhas de struct + asserts/docs, tabela CRC `const` ~20, guarda Drop ~8, `TxeLoaded` ~13, loader/helper `map_span` ~150) | Queda modesta de LOC; queda forte de ramos e estados |
| Linhas `return -1` | **21** | Validação concentrada em prologo puro (`Result`/erros agrupados) + saídas de IO/CRC; **0 frees manuais** nas saídas | Em vez de 21 pontos espalhados lembrando cleanup, erros convergem para `Drop` |
| Chamadas manuais `heap::kfree(buf)` | **19** (`grep -c kfree(buf)` = 19) | **0 `kmalloc`/`kfree` de arquivo** e cleanup de frames mapeados centralizado no `Drop` (só o caminho frio trivial do bloco não mapeado) | Acaba a classe de vazamento por esquecer `kfree`/`pml4` em erro (`elfexec.rs:284, 292`, `syscall.rs:1014`) |
| Loops | **4 `while` + 1 `for`** (phdr `:153`, map `:231`, copy `:260`, stack `:288`, hex `:19`) | Helper `map_span` com **1 `while` de blocos** (reutilizado nas 4 faixas) + loop interno curto sobre `0..k` páginas lidas | Acabam cursor `off`/`chunk` parcial, alinhamento `p_vaddr` e skips `pa == 0` |
| Structs de formato | 2 structs (`Elf64Ehdr` **14 campos**, `:32-48`; `Elf64Phdr` **8 campos**, `:50-60`) = **22 campos** | **1 struct** `TxeHeader` (19 campos no total contando arrays, em 128 B fixos) | Sem phdrs, `e_ident`, `p_paddr`, `p_align`, `p_offset` |
| Ramos de decisão (`if` / `match` no arquivo) | **32 `if`** e **4 `match`** | **~14–18 `if`** agrupados na validação + helper de mapeamento | Morrem checks de `EI_CLASS`/`EI_DATA`/`e_machine` (`:111`), `e_phnum`/`e_phoff` (`:118-140`), `p_filesz>p_memsz` (`:166`), congruência (`:188`), `seg_vend>user_limit` (`:201`), `p_type != PT_LOAD` (`:156`), `PF_W` por segmento (`:219`) |
| BSS e passagem para scheduler no caminho `.txe` | `bss_ranges` `[16][2]` (256 B na kstack de `syscall.rs:942`) + `bss_n` + `demand_bss`/`demand_bss_n` em `Task` (`sched.rs:63-64`) e loop em `sched_spawn_user` (`:2068-2079`) | `.txe` passa `bss_n = 0` e `bss_flat = null`: **0 ranges copiados e 0 ranges demand-BSS** no caminho `.txe` | Na aposentadoria do ELF, remove também `bss_ranges` da stack de kernel e ~35–40 linhas de `sched.rs` (`demand_bss` e branch em `sched_user_demand_grow`) |
| Realocação / RTAB | Nenhuma no loader (mas `ET_DYN` entra sem realocar por `e_type` não checado) | **Zero**, por construção e por política (`ET_EXEC` checado no packer + `load_base` fixo) | Não importamos a complexidade da RTAB de `.drv` (`mk_drv.py:127-198` + `module.rs:355-417` ≈ 190 linhas somadas) |
| Shootdowns de TLB no load | 1 por página via `vmm_map_page_in` (`vmm.rs:199-200`): ~29,6 mil em `web` | 1 por bloco de até 64 páginas (`vmm_map_range_in`, `vmm.rs:205-225`): ~460 shootdowns em `web` | **Redução de ~60x em IPIs** de shootdown no load de `web`, sem editar `vmm.rs` |

Simplificações colhidas fora de `elfexec.rs` quando ELF for aposentado:
- `syscall.rs`: buffer `bss_ranges` (`:942`), passagem FFI (`:952-953`) e
  hardcode `srv_path` de `txserver` (`:1022-1035`, 14 linhas); hack `"calc"` na
  syscall 47 (`:1965-1982`, 18 linhas) quando `win_w`/`win_h` cobrirem geometria.
- `sched.rs`: parâmetros `bss_flat`/`bss_n_in` (`:1982-1983`), loop de
  `demand_bss` (`:2068-2079`), campos `demand_bss`/`demand_bss_n` em `Task`
  (`:63-64`) e branch `is_bss`/`demand_bss` em `sched_user_demand_grow`
  (`:3197, 3207-3216`) — ~40 linhas e ~260 B por slot de `Task` (×`MAX_TASKS = 128`,
  `sched.rs:29` → ~33 KB a menos no array estático `TASKS`).

---

## 5. Contrato com o runtime (stack inicial e `rt0`)

### Decisão v1: stack inicial idêntica à atual

Layout mantido byte a byte (montado em `syscall.rs:964-1000` e documentado em
`user/rust/ironui/src/rt0.rs:7-24`):

```text
RSP % 16 == 0 na entrada de _start (iretq de sched_spawn_user: cs=0x23, ss=0x1b,
rflags=0x202, regs gerais zerados pelo memset de InterruptFrame em sched.rs:2033-2049)

[RSP +  0] = 0                       (sentinela de retorno — NÃO é argc!)
[RSP +  8] = argc                    (u64; kernel garante 1 <= argc <= 16)
[RSP + 16] = argv[0]                 (*const u8, C-string)
...
[RSP + 16 + 8*(argc-1)] = argv[argc-1]
[RSP + 16 + 8*argc]     = NULL       (terminador de argv)
[RSP + 24 + 8*argc]     = NULL       (terminador de envp)
... strings C NUL-terminated nos endereços acima ...
```

Detalhes preservados de `proc_exec_tid`:
- Quando caller passa `argv` nulo ou `argc == 0`, o kernel sintetiza `argc = 1` com
  `argv[0] = path` do programa (`syscall.rs:983, 995-998`), logo `argc >= 1`
  sempre.
- Padding para alinhamento de 16 B segue a regra de paridade de qwords de
  `syscall.rs:984-989`.
- Strings ficam acima do `RSP` final — sustentando as fatias `'static` de
  `rt0::args()`/`argv_raw()` (`rt0.rs:21-24`).

### Por que v1 não usa página aux/argv em endereço fixo

1. **Não simplifica o loader:** `elfexec.rs` hoje **não** monta `argc`/`argv` — só
   mapeia stack e devolve `stack_top`. Quem monta argumentos é `proc_exec_tid`
   (`syscall.rs:964-1000`). Mudar para página fixa não remove nada de `elfexec`/
   `txeexec`; apenas moveria o código e adicionaria um VA fixo extra para reservar
   entre stack demand-grow, heap (`0x4000_0000`), mmap (`[64, 256)` MiB) e arena FX
   (`0x1000_0000`).
2. **Quebraria `rt0` sem ganho:** mudaria `init_from_stack` (`rt0.rs:91-112`), o
   contrato do `_start` naked da macro `entry!` (`rt0.rs:168-180`, que salva `rsp`
   em `rsi`) e obrigaria recompilar/retestar os 10 apps `entry!` — alguns de fato
   usam argumentos (ex.: `editor` lê `argv[1]` em `editor/src/main.rs:674-695`, e
   `arquivos` passa paths via `sys_launch_gui_argv` em `arquivos/src/main.rs:389-402`).
3. Perderia a sentinela `[RSP] = 0` anti-retorno e exigiria magic/versão numa
   página aux adicional.

### Quanto `rt0` e os `_start` mudam

- `user/rust/ironui/src/rt0.rs`: **0 linhas de código** (no máximo atualização de
  1 linha de comentário em `rt0.rs:4` citando que `proc_exec_tid` monta stack para
  ELF e `.txe`).
- 10 apps com `ironui::entry!`: **0 linhas** de `main.rs` alteradas pelo formato.
- 5 `_start` próprios (`txserver`, `trixiesell`, `logsvc`, `nettest`, `dhcpclient`):
  **0 linhas** (não leem stack). Para estes, só mudam paths de launcher quando o
  nome do arquivo for renomeado para `.txe` (seção 7.2).

Melhorias pequenas e independentes do formato (opcionais, não requisitos de `.txe`):
- `push_user_qword`/`push_user_str` (`syscall.rs:916-935`) hoje ignoram
  silenciosamente `pa == 0` (`:919, 930`). Como `.txe` mapeia `stack_size` eager,
  `pa != 0` sempre; ainda assim podem retornar `bool` e falhar o exec limpo (~5
  linhas).
- `proc_exec` C lê `argv` cru em `syscall.rs:973` sem `touch_user_range`. É seguro
  nos callers atuais (`kmain.rs` passa `null`; syscalls 46/47 passam `kav` na
  kstack, `:1854-1856, 2006-2008`). Documentar esse pré-requisito no ponto C.

---

## 6. Pipeline de build (`scripts/mk_txe.py` e sidecar)

### 6.1 Estratégia: wrap de `PT_LOAD` estilo `mk_drv.py` (sem RTAB)

Na v1, **não** exigir linker script novo nem mudar os 15 `.cargo/config.toml`:
- O `cargo build --release --target x86_64-unknown-none` já produz `ET_EXEC`
  linkado em `0x1000000` com `relocation-model=static` (configs existentes).
- `scripts/mk_txe.py` lê os `PT_LOAD` desse ELF e produz o corpo flat exatamente
  pelo método de `mk_drv.py:105-116`:
  - `base = min(p_vaddr)` (`0x1000000`), `flat` inicializado com zeros até
    `mem_size`, copiando apenas `p_filesz` bytes de cada segmento para
    `flat[p_vaddr - base : p_vaddr - base + p_filesz]`;
  - corpo do `.txe` = `flat[:image_size]`; o restante (`bss_size`) não vai para o
    arquivo.
- Vantagens sobre `objcopy -O binary`:
  - `objcopy` organiza por LMA de seções e inclui **seções alocáveis órfãs**
    colocadas pelo lld fora dos blocos de um `SECTIONS` incompleto (no projeto já
    existem `.got` e `.relro_padding` em segmentos separados; `libmp3wrap.a` do
    `player` pode trazer outras seções se flags mudarem), podendo gerar buracos ou
    arranjo inesperado.
  - Flatten de `PT_LOAD` por `p_vaddr`/`p_filesz` é determinístico, já provado nos
    6 `.drv` do `Makefile` e em `sdk/drv-example`, e gera por construção um mapa
    de memória **byte a byte equivalente** a um carregador ELF ideal (zero em
    gaps e em `p_memsz - p_filesz`).
- **Sem RTAB porque base é fixa por processo:** todos os ponteiros absolutos
  (incluindo `.got` e `R_X86_64_64` em dados) foram resolvidos pelo lld para
  `0x1000000 + off` no link. Evitamos toda a máquina de relocs de `mk_drv.py`
  (`--emit-relocs`, `code-model=small`, proibição de `R_FORBIDDEN` 32-bit, RTAB).
- Conferência feita no host sobre os 15 ELFs release existentes: **15/15 passam em
  todas as regras v1** (`base == 0x1000000`, `ET_EXEC`, páginas de `PT_LOAD`
  disjuntas, não-`PF_W` antes de `PF_W`, `rx_size <= image_size` e `entry` dentro de
  `rx_size`).

### 6.2 Algoritmo e derivação de campos do `mk_txe.py`

Ferramenta em Python stdlib (`struct`, `binascii`, `sys`, `argparse` — mesmo estilo
sem dependências de `mk_drv.py:24-26`). Pode importar `parse_elf` de `mk_drv`
(`from mk_drv import parse_elf`, que já tem guarda `if __name__ == "__main__":` em
`mk_drv.py:213`) ou compartilhar num módulo auxiliar.

CLI proposta:

```text
python3 scripts/mk_txe.py <entrada.elf> <saida.txe> \
    [--name NOME] [--flags LISTA] [--win-w W] [--win-h H] \
    [--win-min-w W] [--win-min-h H] [--stack-size BYTES] \
    [--heap-initial BYTES] [--base 0x1000000] \
    [--info] [--verify-elf <elf_de_referencia>]
```

Metadados de UI (`flags`, `win_w/h`, etc.) passados por CLI em `build-disk.sh`
(com valores default seguros) evitam criar seções custom no ELF ou editar
`Cargo.toml`/`main.rs` dos apps. Os flags de CLI aceitam nomes legíveis
(`gui,no_window` etc.) convertidos para o bitmask v1.

Passos do packer:
1. **Parse e identidade do ELF:** `parse_elf` + checar `data[:4] == b"\x7fELF"`,
   ELF64 x86-64 e **`e_type == ET_EXEC (2)`** (`struct.unpack_from("<H", data, 16)`)
   — rejeita `ET_DYN`/static-PIE no build (lacuna de `elfexec`).
2. **Coletar `PT_LOAD`:** ordenar por `p_vaddr`; `base = min(p_vaddr) & !0xFFF`.
   Exigir `base == args.base` (`0x1000000`).
3. **Validar segmentos:**
   - `p_filesz <= p_memsz` e `p_offset + p_filesz <= len(data)`;
   - congruência `(p_vaddr & 0xFFF) == (p_offset & 0xFFF)` (sanidade do ELF);
   - **páginas 4 KiB disjuntas** entre todos os `PT_LOAD`
     (`[align_down(vaddr), align_up(vaddr+memsz))` pairwise disjuntos) — falha
     dura no build se sobrepuserem, impedindo corrupção silenciosa de load.
4. **Checar ordenação de permissões e derivar `rx_size`:**
   - Verificar que nenhum `PT_LOAD` sem `PF_W` começa em página >= `seg_start` de
     um `PT_LOAD` com `PF_W` (i.e., todos não-W precedem todos W no espaço de
     páginas — condição satisfeita nos 15 atuais).
   - `rx_size = max(align_up(p_vaddr + p_memsz) - base)` entre segmentos sem
     `PF_W` (múltiplo de 4096).
5. **Derivar tamanhos e entry:**
   - `image_size = align_up(max(p_vaddr + p_filesz) - base, 0x1000)`;
   - `mem_size = align_up(max(p_vaddr + p_memsz) - base, 0x1000)`;
   - `bss_size = mem_size - image_size` (`>= 0`, múltiplo de 4096; caudas de BSS
     que cabem dentro da última página de `image_size` ficam zero no próprio
     `flat[:image_size]`);
   - `entry_offset = e_entry - base` (`e_entry` lido em offset 24 do ELF —
     `mk_drv.py:51` já lê `e_phoff` em 32; ler `e_entry` com
     `struct.unpack_from("<Q", data, 24)`). Se `parse_elf` encontrar símbolo
     `_start` na `symtab` (quando presente), conferir coerência com `e_entry`.
6. **Validar invariantes v1 antes de escrever:**
   - `rx_size <= image_size`, `0 < entry_offset < rx_size` e o byte de `e_entry`
     pertence a um `PT_LOAD` com `PF_X` (`p_flags & 1 != 0`);
   - `load_base + mem_size <= 0x0F00_0000` (240 MiB — passa em `web`, que termina
     em `0x83d6000` ≈ 131,8 MiB);
   - `stack_size` default `65536` (múltiplo de 4096 entre `0x10000` e `0x400000`),
     `heap_initial` default `0` (múltiplo de 4096 e `<= 0x0400_0000`).
7. **Preencher `flat`:** `flat = bytearray(mem_size)`; para cada `PT_LOAD`,
   `flat[p_vaddr-base : p_vaddr-base+p_filesz] = data[p_offset : p_offset+p_filesz]`.
   Corpo do arquivo = `bytes(flat[:image_size])`.
8. **Montar header e CRC:**
   - Preencher `name[32]` (UTF-8/ASCII até 31 bytes + NUL) e `abi_version = 1`,
     `reserved` de 32 zeros, `checksum = 0`.
   - `header` de 128 B + `corpo` → `img`.
   - `crc = binascii.crc32(img[:0x3C] + img[0x40:]) & 0xFFFFFFFF` (bytes de
     `img[0x3C:0x40]` são zero no momento do cálculo, mas a fórmula explícita por
     fatias reflete exatamente a regra de verificação do kernel, que pula o campo).
   - `struct.pack_into("<I", img, 0x3C, crc)`.
   - Escrever `saida.txe` e imprimir resumo (estilo `mk_drv.py:209`):
     `"<out>: <total> bytes (image ..., bss ..., rx ..., entry 0x...)"`.
9. **Modo `--info`:** lê um `.txe` existente, imprime todos os campos decodificados
   e informa se o CRC está correto (sem precisar de ELF).
10. **Modo `--verify-elf <elf>` (teste de equivalência byte a byte no host):**
    - Lê o `.txe` e valida magic/version/header_size/CRC/tamanho exato;
    - reconstrói em memória Python o mapa esperado do ELF original:
      `esp` de zeros de tamanho `mem_size` com `p_filesz` bytes de cada `PT_LOAD`
      copiados em `p_vaddr - base`;
    - compara `corpo_txe` + zeros de `bss_size` contra `esp` (`bytes == bytes`) e
      confere `load_base + entry_offset == e_entry` do ELF e flags de página RX
      (`rx_size`) cobrindo o `entry`;
    - exit code != 0 com diagnóstico exato do primeiro byte divergente se falhar.
    - **Este teste não roda QEMU** e deve passar nos 15 ELFs atuais antes da
      integração em `build-disk.sh`.

### 6.3 Tamanhos reais medidos

Valores derivados dos 3 ELFs reais (`readelf` + script Python):

| App | `entry_offset` | `rx_size` | `image_size` (no arquivo) | `bss_size` (só RAM) | Tamanho `arquivo.txe` | ELF release hoje | Fim de VA (`load_base + mem_size`) |
|---|---|---|---|---|---|---|---|
| `calculadora` | `0x29d0` | `0x9000` | `0xb000` (45.056 B) | `0x25000` | **45.184 B** | 32.136 B | `0x1030000` |
| `arquivos` | `0x3100` | `0x1f000` | `0x22000` (139.264 B) | `0x25000` | **139.392 B** | 125.400 B | `0x1047000` |
| `web` | `0x4c90` | `0x31000` | `0x58000` (360.448 B) | `0x737e000` (~115,49 MiB) | **360.576 B** | 347.432 B | `0x83d6000` (~131,8 MiB) |

O `.txe` fica apenas ~13 KB maior que o ELF release (~195 KB somados nos 15, numa
partição ext3 de ~535 MiB — `ROOT_SIZE = 560968704` em `build-disk.sh:12`). A
diferença vem só dos gaps de página entre segmentos que no ELF são buracos de
`p_offset` e no flat viram zeros mapeáveis. Em `web`, os 115,49 MiB de BSS ficam
fora do arquivo (só existem na RAM).

### 6.4 Encaixe em `build-disk.sh` (e por que Makefile não muda)

- **`Makefile` não precisa mudar para os apps:** ele só builda kernel e `.drv`
  (`Makefile:70-236`); todos os 15 apps já são buildados diretamente em
  `scripts/build-disk.sh`. (`Makefile:85` gera `drivers.txt` do ramdisk apenas com
  drivers — `txserver` e apps ficam no disco ext3, conforme comentário de
  `Makefile:81`, então `Makefile` não referencia paths de apps.)
- **`scripts/build-disk.sh`:**
  1. Estender `build_app_rs` (`:51-56`) para aceitar metadados (ex.:
     `build_app_rs crate binname dst_sem_ext flags win_w win_h`):
     - `cargo build --release --target x86_64-unknown-none` inalterado;
     - copiar ELF para `build/debug/$binname.elf` (sidecar, seção 6.5);
     - chamar `python3 scripts/mk_txe.py ...release/$2 "$3.txe" --name ... --flags
       "$4" --win-w "$5" --win-h "$6"` (falha duro com `set -euo pipefail` de `:6`
       ou checagem explícita `|| { echo ERRO...; exit 1; }` como o próprio helper
       já faz para cargo).
  2. Fazer os 5 blocos inline (`txserver` `:69-71`, `trixiesell` `:77-79`, `logsvc`
     `:81-83`, `gputest` `:87-89`, `nettest` `:91-93`) passarem pela própria
     `build_app_rs` estendida (ou helper comum idêntico), unificando wrap e
     sidecar dos 15.
  3. **Limpeza de `build/stage` antes de montar imagem (obrigatório na
     migração):** hoje `build-disk.sh:15-16` limpa `$STAGE/system`, `$STAGE/sistema`
     e `$STAGE/aplicativos/Navegador`, mas **não limpa os `bin/` de
     `$STAGE/aplicativos`**. Se instalarmos `bin/editor.txe` sem limpar,
     `bin/editor` ELF antigo continua em `build/stage` e entra no `mkfs.ext3`
     (`build-disk.sh:104`), mascarando referências não migradas. Limpar os
     diretórios de binários antigos ou todo `$STAGE` no início do script (o
     script já copia `rootfs/.` para `$STAGE` em `:17`, logo `rm -rf "$STAGE"`
     antes de recriá-lo é compatível com a estrutura — ou remoção mirada dos
     subdiretórios `bin/` e paths antigos).
  4. Atualizar a chamada de pacote de exemplo em `build-disk.sh:64` para usar o
     `.txe` e `exec_name` com extensão:
     `python3 scripts/mk-txpk.py "$STAGE/usuario/exemplo.txpk" "$STAGE/aplicativos/Calculadora/bin/calculadora.txe" calculadora.txe`.
     `scripts/mk-txpk.py` **não precisa mudar código**: ele só escreve
     `exec=bin/{exec_name}` (`:10`) e entrada `bin/{exec_name}` (`:21`), logo
     `exec_name = calculadora.txe` produz `exec=bin/calculadora.txe` e entrada
     `bin/calculadora.txe` corretamente.
  5. Manifests em `rootfs/aplicativos/*/manifest.txpk` (`exec=bin/<nome>`) mudam
     para `exec=bin/<nome>.txe` na mesma wave de cada app (seção 7).

### 6.5 Símbolos, `objdump`/`readelf` e sidecar `build/debug/`

- **Sidecar `.elf` é aceitável e segue precedente do kernel:** `build-disk.sh:47-48`
  já gera `build/kernel.stripped.elf` para boot enquanto preserva
  `build/kernel.elf` (`:100` ainda copia `kernel.elf` para o rootfs).
- Para `.txe`:
  - O sidecar de debug fica em **`build/debug/<nome>.elf`** — fora de
    `build/stage`, portanto **não é gravado no `full-now.img`** (não infla a
    imagem nem aparece para o `arquivos`).
  - Como o ELF linkado tem exatamente a mesma base (`0x1000000`) e mesmo layout
    de `load_base` do `.txe`, **endereços de `objdump`/`addr2line` batem 1:1 com
    RIPs de usuário do `.txe`**:
    - `objdump -d build/debug/arquivos.elf`;
    - `addr2line -e build/debug/arquivos.elf 0x1003xxx`;
    - `gdb build/debug/arquivos.elf`.
  - **Nada se perde em release comparado a hoje:** os ELFs release atuais já não
    têm `.symtab` nem `.debug_*` (`strip = true` e perfil release sem debug).
  - Se quisermos DWARF/símbolos no sidecar de desenvolvimento, usar
    `CARGO_PROFILE_RELEASE_DEBUG=1` no `cargo build` (ou profile auxiliar de
    desenvolvimento) sem mexer nos 15 `Cargo.toml`: **o `.txe` gerado sai
    byte a byte idêntico e do mesmo tamanho**, porque seções `.debug_*` e
    `.symtab` não são `PT_LOAD` e `mk_txe.py` só copia `p_filesz` de `PT_LOAD`.
- Inspecionar um `.txe` sem sidecar:
  - `mk_txe.py --info app.txe` mostra header e status do CRC;
  - disassembly puro do corpo (como header não é mapeado, o byte 0 do corpo está
    em `0x1000000`): extrair o corpo pulando 128 B, ex.:
    `dd if=app.txe bs=128 skip=1 status=none of=/tmp/corpo.bin` e então
    `objdump -D -b binary -m i386:x86-64 --adjust-vma=0x1000000 /tmp/corpo.bin`
    (ou `--start-address`/`--stop-address` para uma função específica). Na prática,
    para debug de código recomenda-se sempre o sidecar `.elf`.

### 6.6 Alternativa futura com linker script (fora da v1 inicial)

Se no futuro se quiser `.rodata` estritamente R-only separado de `.text` RX
(3 regiões de permissão em vez de R-X prefixo + RW-NX) ou posicionamento de
seções mais rígido:
- Criar `user/linker-txe.ld` com `ENTRY(_start)`, base `0x1000000`,
  `.rodata ALIGN(4K)` e `.text ALIGN(4K)` (ou `.rodata` separada R-NX se houver
  3ª faixa no header numa versão futura), `.data`/`.got`/`.bss` alinhados a 4K e
  `/DISCARD/` de `.comment`/`.eh_frame*`/`.note*`, com símbolos de fronteira
  (`__rx_end`, `__image_end`, `__mem_end`).
- Substituir `link-arg=--image-base=0x1000000` por
  `link-arg=-T../linker-txe.ld` nos `.cargo/config.toml` (caminho relativo ao CWD
  de invocação do cargo, `user/rust/<crate>`), mantendo
  `relocation-model=static` (essencial para não gerar static-PIE).
- Mesmo nessa variante, preferir continuar extraindo bytes de `PT_LOAD` no Python
  em vez de `objcopy -O binary` para evitar surpresas de LMA/seções órfãs.
- **Não faz parte do escopo v1:** adiaria a migração sem necessidade, pois
  `elfexec` hoje já não torna `.rodata` não-executável e `rx` unificado R-X +
  `rw` NX é estritamente mais protegido que o ELF atual.

---

## 7. Migração para `.txe` e aposentadoria do ELF

### 7.1 Loader duplo por magic

- Em `proc_exec_tid` (`syscall.rs:937`), ler os 4 primeiros bytes do arquivo antes
  de chamar loader:
  - `b"TXE\0"` → `txeexec::txe_load_user`;
  - `\x7fELF` → `elfexec::elf_load_user` (código legado intocado durante a
    convivência, exceto o cleanup externo de `pml4` em falha posterior de
    `proc_exec_tid`);
  - outro → `-1` com log claro.
- **Por que magic e não extensão `.txe`:** pacotes `.txpk` de terceiros especificam
  o binário por string `exec=` (`instalador/src/main.rs:228-229`) e podem estar
  em qualquer diretório. Por magic, ELF antigo em pacote antigo continua
  funcionando na transição e `.txe` funciona com ou sem a extensão no nome.
- **Stack e `sched_spawn_user` comuns aos dois caminhos:** garante impossibilidade
  de divergência do contrato de runtime entre ELF e `.txe` durante a transição.
- **Telemetria de migração:** log KLOG rate-limited/contador no ramo ELF legado
  (`[KLOG] exec ELF legado: <path>`). Serve como critério objetivo de aposentadoria
  (zero ocorrências em bateria completa) em vez de suposição.

### 7.2 Lista completa de referências de path afetadas

Ao renomear um executável de `bin/foo` para `bin/foo.txe`, **todas** as strings
abaixo que apontam para aquele binário devem mudar **no mesmo commit** (nunca
separar binário de callers).

**Kernel:**
1. `kernel/rust/kbase/src/syscall.rs:1022` — `srv_path =
   b"/system/txserver/bin/txserver\0"` (controle de `GFX_SERVER_TID`; coberto por
   `TXE_FLAG_GFX_SERVER` + política segura, ou string atualizada no mesmo commit).
2. `kernel/rust/kbase/src/kmain.rs:480` — `/system/txserver/bin/txserver`
   (`launch_graphics_server`).
3. `kernel/rust/kbase/src/kmain.rs:504` — `/system/txserver/bin/logsvc`.
4. `kernel/rust/kbase/src/kmain.rs:512` — `/system/txserver/bin/dhcp-client`.
5. `kernel/rust/kbase/src/kmain.rs:520` — `/system/txserver/bin/navegador`
   (`navegador_launcher` está `#[allow(dead_code)]` em `:517` e o binário não é
   buildado em `build-disk.sh` — aproveitar para remover/atualizar limpando).
6. `kernel/rust/kbase/src/kmain.rs:528` — `/system/txserver/bin/nettest`.
7. `kernel/rust/kbase/src/kmain.rs:542` — `/system/trixiesell/bin/trixiesell`.

**Userspace (auto-paths ou cross-paths hardcoded):**
8. `user/rust/arquivos/src/main.rs:370` —
   `b"/aplicativos/Instalador/bin/instalador\0"` (lançado ao abrir `.txpk`).
9. `user/rust/arquivos/src/main.rs:400` —
   `b"/aplicativos/editor/editor\0"` (fallback de `.txt`/`.log` etc.; **já está
   divergente** do local real de instalação em `build-disk.sh:59`,
   `/aplicativos/Bloco de Notas/bin/editor` — corrigir para o path real `.txe` no
   mesmo commit da migração do editor).
10. `user/rust/gputest/src/main.rs:294` — `b"/system/txserver/bin/gputest\0"`
    (self-respawn via syscall 47).
11. `user/rust/terminal/src/main.rs:2207` —
    `b"/system/txserver/bin/gputest\0"` (comando builtin `gputest` do terminal).
12. `user/rust/terminal/src/main.rs:2396` —
    `b"/aplicativos/Terminal/bin/terminal\0"` (self-respawn do terminal).
13. `user/rust/terminal/src/main.rs:2417` — `term.env_set(b"SHELL\0",
    b"/aplicativos/terminal.txpk/bin/terminal\0")` (string de ambiente apenas;
    ajustar informativamente se desejado, sem impacto de exec hoje).
14. `user/rust/web/src/main.rs:5246` — `b"/aplicativos/Web/bin/web\0"`
    (self-respawn quando `fx_init` não acha janela).

**Rootfs, build, manifests e pacotes:**
15. **9 manifests** `rootfs/aplicativos/*/manifest.txpk` (`exec=bin/<nome>`):
    `Arquivos`, `Bloco de Notas`, `Calculadora`, `Configuracoes`, `Instalador`,
    `Monitor`, `Player`, `Terminal`, `Web`. O dock lê `exec` via shell
    (`trixiesell`) e alimenta `DYN` do `txserver` (preenchido em
    `txserver/src/main.rs:875-876` e lançado por `sys_launch_gui` em `:576` e
    `:1228`), portanto atualizar `exec=` propaga o path do dock automaticamente.
16. `scripts/build-disk.sh` — destinos de `build_app_rs` (`:57-62, 65-66, 85, 96`),
    destinos inline (`:71, 79, 83, 89, 93`) e chamada `mk-txpk.py` (`:64`).
17. `scripts/mk-txpk.py` — sem mudança de lógica (`exec_name` já vai inteiro para
    `exec=bin/{exec_name}` e `bin/{exec_name}` em `:10, 21`); basta passar
    `calculadora.txe` na chamada. Atualizar docstring de uso se quiser clareza.
18. `user/rust/instalador/src/main.rs` — lê `exec` do manifest (`:228-229`) e o
    usa como caminho do pacote sem checar magic ELF ou extensão (`grep` por
    `ELF`/`0x7f` sem ocorrências); instala `bin/foo.txe` de `.txpk` novos
    transparentemente. Pacotes `.txpk` antigos contendo ELF continuam funcionando
    enquanto durar o loader duplo.

**Duplo-clique de `.txe` no `arquivos` (`open_file`, `arquivos/src/main.rs:351-411`):**
- Arquivo sem extensão vai direto a `sys_launch_gui` (`:380-382`). Arquivo
  `editor.txe` tem `ext = ".txe"` (não vazia): consulta `load_default_app(".txe")`
  (`:385`), que lê `/usuario/trixie/.config/gui/mime.cfg` (`:288`). Não há
  `mime.cfg` em `rootfs/` (verificado por busca de arquivos), então retorna
  `false` (`:290-291`), não casa com `.txt`/`.bmp` e cai no fallback
  `sys_launch_gui(fullpath, name)` da linha **`:410`** — **lança normalmente**.
- Opcional (P): adicionar caso explícito `.txe` junto ao `.txpk` em
  `arquivos/src/main.rs:355` para abrir direto em `sys_launch_gui` sem depender de
  fallback e ficar imune a um `mime.cfg` futuro que mapeie `.txe` para editor.

### 7.3 Ordem de migração (waves)

Regras de ouro das waves:
- **Um commit = conjunto autoconsistente:** binário renomeado, destino em
  `build-disk.sh`, `manifest.txpk` (quando houver) e todos os strings de callers
  da tabela 7.2 mudam juntos.
- **Renomeação separada de mudança de comportamento:** na wave que troca ELF por
  `.txe`, manter self-respawns e fluxo de janela atuais funcionando (atualizando só
  o path do self-respawn). Simplificações como remover self-respawn ou rotear
  syscall 46 via `GUI` ficam para commits separados posteriores, para isolar
  variáveis em caso de falha.
- **Validação pelo gerente:** testes em QEMU (imagem de teste/cópia) e HW seguindo
  `docs/REGRAS-DE-TRABALHO.md` (um QEMU por vez, coordenado pelo gerente; este
  documento não executa QEMU).

**Wave 0 — infraestrutura (0 binários `.txe` obrigatórios na imagem ainda):**
- Entregar T1 (`mk_txe.py` + `--verify-elf`) e T2 (loader kernel `txeexec.rs` +
  dispatch por magic + cleanup de `pml4` em erros de `proc_exec_tid` +
  `heap_initial` em `sched_spawn_user`) e a parte aplicável de T3 (consumo de
  `win_w`/`win_h`/`name` no caminho de geometria de `.txe` e política segura de
  `GFX_SERVER` para `.txe`, mantendo fallback para ELF).
- Rodar `mk_txe.py` + `--verify-elf` nos **15 ELFs existentes** no host: 15/15
  devem passar com equivalência byte a byte.
- Opcional: incluir T4 (hardening NX/`present` de demand-grow) em commit separado
  antes ou depois da Wave 0 para endurecer ambos os formatos.

**Wave 1 — piloto GUI e apps folha (`ironui::entry!`):**
1. **`calculadora` (piloto):** `bin/calculadora.txe`, `exec=bin/calculadora.txe` em
   `rootfs/aplicativos/Calculadora/manifest.txpk`, `flags = GUI`,
   `win_w = 338`, `win_h = 445` (mesma área cliente que hoje resulta de outer
   `340×480`), e atualização da chamada `mk-txpk.py` em `build-disk.sh:64`. Prova
   `rt0` inalterado e geometria por header sem hack `"calc"`.
2. **`configuracoes` e `monitor`** (apps independentes sem referências cruzadas
   externas): destinos `.txe` + manifests `exec=...txe` em commit(s) simples.
3. **`arquivos` + `instalador` + `editor` juntos num único commit:** destinos
   `.txe` + 3 manifests `exec=` + `arquivos/src/main.rs:370` (path `.txe` do
   instalador) e `:400` (path real `.txe` do editor, corrigindo a divergência
   antiga). Elimina dependência cruzada atômica.
4. **`player`** (prova linkagem com lib C estática `mp3wrap.a` em fixed base):
   destino `.txe` + manifest. Verificar abertura/reprodução após load.

**Wave 2 — serviços e self-respawners:**
5. **`logsvc` + `dhcpclient` + `nettest`** (um commit de serviços): 3 destinos
   `.txe` e `kmain.rs:504, 512, 528` no mesmo commit. Conferir no boot/log que os
   três sobem (arquivo `/var/log/boot.log` atualizado, DHCP lease, veredito nettest).
6. **`terminal` + `gputest` juntos num único commit:** destinos `.txe` + manifests
   + `terminal/src/main.rs:2207` (gputest) e `:2396` (self-path do terminal) +
   `gputest/src/main.rs:294` (self-path do gputest). Manter self-respawn intacto
   neste commit (só troca extensão no path). Testar comando `gputest` digitado no
   terminal e lançamento pelo dock.
7. **`web` (commit próprio):** `bin/web.txe` + `Web/manifest.txpk` +
   `web/src/main.rs:5246` (self-path). Verificar tempo de load (deve melhorar
   muito pelos shootdowns em lote) e comportamento de janela/self-respawn.
   Configuração de `stack_size` maior (ex.: 1 MiB para o parser JS) pode ser
   testada em commit separado imediatamente depois.

**Wave 3 — shell e compositor (sistema crítico):**
8. **`trixiesell`:** `bin/trixiesell.txe` + `kmain.rs:542` no mesmo commit. Seu
   registro usa syscall 129 (`trixiesell/src/main.rs:931`), independente de path
   e de `GFX_SERVER_TID`. Conferir dock e delegação shell↔compositor.
9. **`txserver` por último (commit próprio):** `bin/txserver.txe` + `kmain.rs:480` +
   `TXE_FLAG_GFX_SERVER` no header passado no `build-disk.sh` com política segura
   honrada (ou `syscall.rs:1022` atualizado junto como rede extra). Conferir que
   `GFX_SERVER_TID` foi definido (desktop compõe, janelas abrem, syscalls
   gateadas funcionam). Remover o fallback de `srv_path` somente na aposentadoria.
10. **Faxina de stage:** garantir que `build/stage` não contenha nenhum ELF antigo
    em `bin/` (limpeza reforçada no `build-disk.sh` — seção 6.4).

### 7.4 Critérios objetivos de aposentadoria do ELF

Condições necessárias antes de abrir o ticket de remoção do ELF:
1. Os **15 binários** do `build-disk.sh` são instalados apenas como `.txe`; uma
   checagem automatizada no `build-disk.sh` (antes do `mkfs.ext3` de `:104`) falha
   se encontrar qualquer arquivo começando com `\x7fELF` nos diretórios `bin/` de
   `build/stage`.
2. **Zero ocorrências** do log/contador `"exec ELF legado"` em bateria completa de
   uso no QEMU e em pelo menos uma sessão de HW: dock/ícones, duplo-clique no
   `arquivos`, instalação e lançamento de `.txpk` novo pelo `instalador`, comando
   `gputest` no `terminal`, auto-launch/restart de `web`/`terminal`, e os
   serviços (`logsvc`, `dhcp-client`, `nettest`, `trixiesell`, `txserver`).
3. Decisão de compatibilidade explícita registrada: após o corte, ELF deixa de ser
   formato executável de app (inclusive em `.txpk` antigos). Apps de terceiros
   passam a empacotar `.txe` via `scripts/mk_txe.py`. Para dar ao desenvolvedor
   externo o mesmo caminho validado que `.drv` tem, incluir **`sdk/txe-example/`**
   com `build.sh` espelhando `sdk/drv-example/build.sh` (que `build-disk.sh:44-46`
   já compila a cada build para validar o contrato externo de `.drv`).
4. Documentação pública atualizada (após remoção) sobre o formato `.txe` e a
   ferramenta `mk_txe.py`.

**O que o ticket de aposentadoria remove:**
- `kernel/rust/kbase/src/elfexec.rs` (319 linhas), `mod elfexec;` em
  `kernel/rust/kbase/src/lib.rs:56`, `kernel/include/kernel/elf.h` (sem callers C)
  e o ramo ELF do dispatcher em `proc_exec_tid` (ficando magic `TXE` apenas).
- Em `syscall.rs`: `bss_ranges`/`bss_n` locais (`:942-943`), o parâmetro
  `srv_path` hardcoded de `txserver` (`:1022-1035`), e o hack de título `"calc"`
  (`:1965-1982`). `proc_exec` C mantém assinatura e retorno para `kmain.rs`.
- Em `sched.rs`: parâmetros `bss_flat`/`bss_n_in` de `sched_spawn_user`
  (`:1982-1983`), loop de `demand_bss` (`:2068-2079`), campos
  `demand_bss`/`demand_bss_n` em `Task` (`:63-64`) e branch `is_bss`/`demand_bss`
  de `sched_user_demand_grow` (`:3197, 3207-3216`), ajustando a assinatura em
  `kernel/include/kernel/sched.h:56` (o único caller é `syscall.rs`).

### 7.5 Riscos da transição e mitigação

1. **ELF antigo sobrevivendo em `build/stage` e mascarando launcher não migrado:**
   `build-disk.sh:15` não limpa `$STAGE/aplicativos`. Mitigação: limpeza de
   `$STAGE` (ou de todos os `bin/`) no build e verificação pós-stage de ausência
   de ELF.
2. **Path hardcoded esquecido num caller ou manifest:** lista completa e
   verificada por `grep` na seção 7.2. Mitigação: mudança atômica por wave com
   caller + manifest no mesmo commit e checagem por `grep` de `bin/<nome>`
   sem `.txe` antes de commitar.
3. **`txserver` subindo sem `GFX_SERVER_TID` após renomeação:**
   `syscall.rs:1022` depende do path exato. Mitigação: `txserver` migra por último
   com `TXE_FLAG_GFX_SERVER` + política segura ativa (ou string atualizada no
   mesmo commit) e teste gráfico completo.
4. **Bug de packer produzindo imagem incorreta:** mitigado por `--verify-elf`
   (igualdade byte a byte da imagem em memória contra os `PT_LOAD` nos 15 ELFs no
   host), validação de invariantes no packer e CRC32 conferido no kernel antes
   de spawnar. O kernel não spawna imagem com CRC inválido.
5. **Race pré-existente de janela (`PENDING_WIN_SLOT` + attach pós-spawn):**
   não é criada nem curada pelo `.txe` por si só (detalhes em seção 9 e T5).
   Mitigação de transição: **não remover self-respawns no mesmo commit da
   renomeação**, pois eles já absorvem casos de `fx_init` sem janela hoje. Tratar
   de `PENDING_WIN_SLOT`/ordem de attach em ticket separado (T5).
6. **Quebra de pacotes `.txpk` ELF antigos após aposentadoria:** intencional e
   anunciada nos critérios da seção 7.4; durante toda a convivência eles seguem
   executáveis via fallback por magic. O `instalador` não quebra ao instalar
   (manipula tar e strings de `exec`).

---

## 8. Tickets e estimativas (T1–T5)

### 8.1 Escala P/M/G e tickets de infraestrutura

Escala (tamanho de implementação + revisão, não apenas linhas escritas):
- **P (pequeno):** ~até 150–250 linhas novas ou delta mecânico em 1–3 arquivos,
  baixo acoplamento, sem mudança de política de kernel; verificação majoritária
  no host ou boot simples.
- **M (médio):** ~250–500 linhas ou mudança coordenada em 3–6 arquivos incluindo
  `syscall.rs`/`sched.rs`, com caminhos de erro e integração `build-disk.sh`;
  exige boot de validação cuidadoso.
- **G (grande):** refactor cross-subsystem (VMM, SMP, ownership de janelas etc.),
  alto risco de concorrência ou blast radius grande; deve ser subdividido em
  subtickets menores antes de executar.

| Ticket | Escopo | Tamanho | Justificativa |
|---|---|---|---|
| **T1 — `scripts/mk_txe.py` (wrap + verificador)** | Flatten de `PT_LOAD` estilo `mk_drv.py` (reuso de `parse_elf`), validação `ET_EXEC`/páginas disjuntas/não-W antes de W/entry em `PF_X`, cálculo `image_size`/`bss_size`/`rx_size`, header 128 B, CRC32 sobre `img[0..0x3C] ++ img[0x40:]`, CLI de flags/geometria/stack/heap, `--info` e `--verify-elf` | **P** (P+, ~250–300 linhas Python, 100% host-side) | Sem RTAB (a parte complexa de `mk_drv.py:127-197` não existe aqui). Totalmente isolado, testável nos 15 ELFs atuais sem tocar kernel nem imagem |
| **T2 — Loader kernel `txeexec.rs` + dispatch por magic + cleanup de `pml4`** | `txeexec.rs` (`TxeHeader`, CRC `const` table, `Pml4Guard` com `Drop` chamando `vmm_release_user_pml4`, helper `map_span` em blocos de 64 páginas via `vmm_map_range_in` com cleanup frio exato de bloco falho, validações v1, faixas RX/RW-NX/BSS/stack), `mod txeexec` em `lib.rs`, dispatch por magic em `proc_exec_tid`, `vmm_release_user_pml4` em falha pós-load de `proc_exec_tid`, parâmetro `heap_initial` em `sched_spawn_user` + `sched.h` | **M** | O módulo puro seria P+, mas toca hot path de `proc_exec_tid`, `sched_spawn_user` e precisa garantir caminhos de erro/OOM e boot real. `lib.rs:56` (`elfexec`) permanece intocado |
| **T3 — Geometria por header (`win_w`/`win_h`/`name`) e `TXE_FLAG_GFX_SERVER` com política segura** | Usar `win_w`/`win_h` do header `.txe` quando não-zero na criação de janela (outer `ww = win_w+2`, `wh = win_h+35`, `cw`/`ch` exatos, mantendo fórmula default quando zero) sem passar pelo hack `"calc"` nesse caso; honrar `TXE_FLAG_GFX_SERVER` apenas sob a regra anti-escalonamento da seção 3.4 | **M** (P+ se reduzido a helper puro de geometria sem mexer em window creation) | Delta pequeno (~40–80 linhas), mas toca o trecho de syscall 47 com `cli`/`sti` e troca de CR3 (`syscall.rs:1945-2035`). Exige teste de launch pelo dock e `txserver`. Fallbacks ELF ficam até aposentadoria |
| **T4 — Hardening mínimo de demand-grow/NX (recomendado, ortogonal ao formato)** | Adicionar `FLAG_NX` nas páginas mapeadas por `sched_user_demand_grow` (`sched.rs:3230`) e `sched_sbrk` (`sched.rs:3295`); guarda `if vmm::vmm_virt_to_phys_in(cr3, page) != 0 { return 0; }` antes de alocar/mapear em `sched_user_demand_grow` (`:3221`) para nunca sobrescrever página presente em protection fault; opcionalmente chamar `vmm_release_user_pml4` nas duas saídas de erro pós-PML4 de `elfexec.rs` (`:284, 292`) | **P** | ~6–12 linhas em `sched.rs`/`elfexec.rs`, beneficia ELF e `.txe`. Nenhum app usa stack/heap executável (não há JIT; `mmap` já tem W^X em `vmm.rs:762-772`) |
| **T5 — Unificação de janela no spawn / fim de `PENDING_WIN_SLOT` / attach antes de enfileirar** | Eliminar singleton global `PENDING_WIN_SLOT` (`syscall.rs:324, 558-565, 809-810`), criar/vincular janela ao `tid`/`cr3` **antes** de `sched_spawn_user` marcar `TASK_READY`/`rq_push` (`sched.rs:2061, 2121`), syscall 46 (ou caminho unificado) honrar `TXE_FLAG_GUI` criando janela diretamente e permitir aposentar self-respawns de `gputest`/`web`/`terminal` | **G** (dividir em subtickets M/G antes de executar) | Concorrência SMP real envolvendo `syscall_win_register`/`win_attach_slot`/`win_current` (`syscall.rs:551-568, 626+, 801-813`), runq/`send_resched` (`sched.rs:2121-2124`), ciclo de vida `irongfx_winbuf_*` e matching por título em `txserver` (`txserver/src/main.rs:989, 1195`). **Não é pré-requisito** para formatar e migrar apps com `.txe` na v1 |

**Ticket separado e URGENTE (fora da numeração T1–T5 do formato):**
- **T-ZOMBIE — Correção de reap de zumbis em `sched.rs` — Tamanho M, prioridade urgente.**
  Independente de `.txe`: os bugs de `sched_reap_zombies`/`sched_waitpid`/tick
  descritos na seção 9.2 corrompem `Task` vivos e retêm CR3/kstacks. Deve ser
  ticketado e executado por conta própria no `sched.rs` (sem misturar com o
  formato `.txe`).

### 8.2 Tamanho da migração por app

Com T1–T3 prontos (wrap não exige mudança no código-fonte dos apps):

| App(s) | Tamanho | O que muda concretamente | Risco principal |
|---|---|---|---|
| Apps GUI sem refs cruzadas (`calculadora`, `configuracoes`, `monitor`) — **por app** | **P** | Destino `bin/<nome>.txe` em `build-disk.sh` + `exec=bin/<nome>.txe` no `manifest.txpk` (+ limpeza do binário antigo no stage). 0 linhas no `main.rs` do app | Muito baixo; `calculadora` prova geometria `win_w`/`win_h` sem `"calc"` |
| `arquivos` + `instalador` + `editor` (1 commit conjunto) | **P** (P conjunto) | 3 destinos `.txe` + 3 manifests + `arquivos/src/main.rs:370` (instalador `.txe`) e `:400` (editor path real `.txe`) no mesmo commit | Falha de abertura de `.txpk` ou `.txt` se path ficar inconsistente — por isso atômico |
| `player` | **P** | Destino `.txe` + manifest | Baixo; link de `libmp3wrap.a` não muda, apenas conferir execução/áudio |
| `logsvc` + `dhcpclient` + `nettest` (1 commit) | **P** | 3 destinos `.txe` + paths em `kmain.rs:504, 512, 528` | Muito baixo; `_start` ignora stack; checagem direta no log/boot |
| `terminal` + `gputest` (1 commit, só renomeação) | **P** | Destinos + manifests + `terminal/src/main.rs:2207, 2396` + `gputest/src/main.rs:294` | Baixo/médio se mantiver self-respawn; vira **M** se remover self-respawn junto (por isso separar) |
| `web` | **M** | Destino `.txe` + manifest + self-path `web/src/main.rs:5246`; validar load de 115,5 MiB de BSS eager (mais rápido por batch, mas RSS física continua ~120 MiB) | Tempo/carga de memória e self-respawn de app grande |
| `trixiesell` | **M** (diff é P, risco é M) | Destino `.txe` + `kmain.rs:542` | Se falhar, shell externo não registra (há shell embutido de fallback no compositor, `kmain.rs:538-539`); validar handshake syscall 129 e dock |
| `txserver` | **M** (diff é P, risco é M) | Destino `.txe` + `kmain.rs:480` + flag `GFX_SERVER` (política segura) ou string em `syscall.rs:1022` | Compositor, `GFX_SERVER_TID` gateando syscalls críticas; testar boot gráfico completo em QEMU e HW |
| **Aposentadoria do ELF** | **M** | Remover `elfexec.rs`, `elf.h`, ramo ELF, `bss_ranges`/`demand_bss` em `syscall.rs`/`sched.rs`/`Task`, hack `"calc"` e fallback `srv_path`; gate pós-stage sem ELF; `sdk/txe-example/` | Remoção em si é simples, mas mexe em `Task` layout e `sched_user_demand_grow`; só entra após critérios de soak da seção 7.4 |

### 8.3 Esforço total esperado

- **Infra v1 (sem T5):** T1 (P) + T2 (M) + T3 (M, podendo ser P+ se isolada em
  helper de geometria) + T4 opcional (P) → cerca de **2–3 tickets M e 2 P**.
- **Migração dos 15 apps:** agrupada nas waves da seção 7.3 em **~6–7 commits de
  migração** (a maioria P, com `web`, `trixiesell`, `txserver` classificados M por
  criticidade).
- **Aposentadoria do ELF:** **1 ticket M** após soak.
- Total aproximado da frente de formato (excluindo T5 e T-ZOMBIE, que são
  independentes): **~10 tickets/commits de execução ao longo de ~5–7 waves**,
  sem necessidade de refactor de VMM ou runtime para chegar à aposentadoria do ELF.

---

## 9. O que o formato `.txe` NÃO resolve

Seção deliberadamente explícita para não atribuir ao formato problemas que
pertencem a VMM, scheduler, janelas, sinais ou segurança.

### 9.1 Corrupção de `.text` / memória em runtime

**O que `.txe` elimina ou melhora (na origem de load):**
- **Sobrescrita de página compartilhada entre `PT_LOAD`:** eliminada por
  construção — imagem única copiada sequencialmente uma vez, e `mk_txe.py` rejeita
  qualquer `PT_LOAD` com páginas compartilhadas no build. Hoje `elfexec`
  sobrescreveria PTEs de segmento anterior com páginas novas zeradas
  (`elfexec.rs:231-253` + `vmm.rs:189`). Nota: hoje `.text` ELF já é mapeado sem
  `PF_W` nos 15 apps (`p_flags=5`), então ring3 já não escreve direto nele pelo
  PTE; o risco atual de corrupção na carga vem de colisão de páginas/cursor/CR3 ou
  falha parcial, não de um `PF_W` em `.text`.
- **Bug de cursor em página ausente (`elfexec.rs:264`):** eliminado — loader
  aborta em qualquer leitura curta/OOM em vez de continuar com `pa == 0`.
- **Load parcial spawnado após OOM (`elfexec.rs:240, 256-258`):** eliminado —
  qualquer falha de frame/IO/CRC aborta antes de `sched_spawn_user` e a guarda
  libera tudo.
- **Permissões mais estritas que ELF hoje:**
  - prefixo `rx` mapeado R-X sem `WRITE`;
  - dados/BSS/`.got` mapeados **RW-NX** (`FLAG_NX` em tudo fora de `rx` — hoje
    `elfexec.rs:218-221` não põe `FLAG_NX` em dados/rodata);
  - stack inicial **NX** (como hoje em `elfexec.rs:299`) — e **NX também nas
    páginas que crescerem por demand-fault/sbrk somente se T4 for aplicado**.
- **Rejeição de binário errado/PIE:** `mk_txe.py` exige `ET_EXEC` na produção e o
  formato é fixo em base; não há chance de carregar `ET_DYN` static-PIE sem
  relocs (`e_type` nunca checado em `elfexec.rs`).

**O que `.txe` NÃO resolve (continua fora do formato):**
- **Escrita via endereço físico por ring0/DMA:** mapear `.text` sem `WRITE` na PTE
  impede escrita por **ring3** naquela VA. Não impede kernel/driver/DMA (ou outra
  tabela de páginas apontando para o mesmo frame físico) de escrever no frame
  físico. Corrupção vinda de ponteiro físico errado ou DMA fora de faixa continua
  possível.
- **VMM/PMM e `PRIV_BIT` sem refcount:** `vmm_map_page_in` continua sobrescrevendo
  PTEs existentes sem checar (`vmm.rs:189`); `vmm_new_user_pml4` continua clonando
  tabelas do kernel (`vmm.rs:561-615`); `vmm_release_user_pml4` continua
  decidindo liberação por `PRIV_BIT` e `phys != va` e pulando a faixa
  `[0x10000000, 0x40000000)` (`vmm.rs:353-397`); `vmm_unmap_range_in` limpa PTEs
  (`pt.add(pt_i).write(0)`) sem devolver saber o que liberou (`vmm.rs:310-344`).
  `.txe` usa essas primitivas com disciplina de janela de VA, mas não as refatora.
- **`sched_user_demand_grow` sobrescrevendo página presente e ignorando `err_code`:**
  `idt.rs:698` chama `sched_user_demand_grow(cr2)` para **todo** `#PF` de usuário
  sem olhar `err_code` (protection fault incluso), e `sched.rs:3221-3231` aloca
  página zerada nova e chama `vmm_map_page_in` sem checar se já existe folha em
  `page` dentro das faixas de stack/heap — podendo substituir conteúdo e vazar o
  frame antigo. Também `touch_user_range` pode chamar
  `sched_user_demand_grow` (`syscall.rs:359-362`). **`.txe` v1 eager não usa
  `demand_bss` (`bss_n=0`), mas ainda pode cair nesse comportamento em faixas de
  stack/heap.** Só o ticket **T4** (guarda de `present` + `FLAG_NX`) mitiga isso.
- **Layout fixo de ilhas de VA e clones de identidade kernel:**
  - Imagem em torno de `0x1000000`, `mmap` em `[64 MiB, 256 MiB)` (`vmm.rs:658-661`),
    arena IronGFX em `0x10000000` (`syscall.rs:2515-2522, 2732-2739` — mapeamento
    que desmapeia a faixa `FX_ARENA_VA` antes de mapear winbuf), heap em
    `0x4000_0000` (`sched.rs:3262`), stack com topo em `0x8000_0000`.
  - `vmm_new_user_pml4` continua clonando folhas de identidade do kernel em
    `pd_idx` `0..15` (`0..32 MiB`) e `508..511` (`0x7F80_0000..0x8000_0000`) de
    `pdpti=1` (`vmm.rs:598-608`), e o PMM continua retendo `[4, 32)` MiB físicos
    por causa disso (`pmm.rs:349-353`). O loop que ORa `FLAG_USER` em todas as
    entradas presentes de `pml4[0..256]` (`syscall.rs:1002-1010` e
    `vmm.rs:632-637`) também permanece — o isolamento real depende das flags
    `FLAG_USER` nos níveis inferiores (PDPT/PD/PT), como já ocorre hoje.
- **Sem ASLR, sem assinatura e sem RELRO extra:**
  - Base fixa `0x1000000` non-PIE → sem ASLR (endereços de código iguais entre
    processos da mesma imagem), por decisão v1.
  - CRC32 detecta **corrupção acidental**, não adulteração maliciosa (qualquer
    autor recalcula CRC32; igual `.drv` hoje). Não há verificação de assinatura
    de `.txpk` nem sandbox de capabilities derivada só de `flags`.
  - `.got` continua na faixa RW-NX (igual `PF_W` de hoje; `GNU_RELRO` não era
    aplicado por `elfexec` e não é aplicado na v1).
- **Ciclo de vida de restart do scheduler (`fix_frame`):** `fix_frame`
  (`sched.rs:980+`, rebuild em `:1145-1190`) continua reconstruindo tarefa com
  `rip = entry_rip` e `rsp = entry_rsp` originais quando considera o frame
  corrompido, **sem resetar `.data` nem `.bss`** — comportamento documentado no
  próprio `trixiesell/src/main.rs:952-956`. Formato não muda `fix_frame` nem
  `entry_rip`/`entry_rsp` (`sched.rs:67-68, 2085-2086`).

### 9.2 Zumbis, retenção de CR3 e bug de `Task` reutilizado (ticket separado e urgente)

Estes problemas existem hoje no scheduler e **não têm relação com formato
binário**. São registrados aqui porque o `.txe` continua passando por
`sched_spawn_user`/`terminate_task_locked`/`sched_reap_zombies`/`sched_waitpid`.
Devem ser tratados num **ticket separado e URGENTE (M) em `sched.rs`**, fora da
execução do formato.

O que foi verificado no código (`kernel/rust/kbase/src/sched.rs`):
1. **`sched_reap_zombies` quase nunca roda e tem buffer fixo de 8 slots:**
   - `ZOMBIE_SLOTS = 8` e arrays estáticos `ZOMBIE_CR3[8]`, `ZOMBIE_STACK_BASE[8]`,
     `ZOMBIE_IDX[8]` (`:168-173`).
   - Única chamada a `sched_reap_zombies` no repo: dentro de `sched_spawn_user`
     (`:1997`, sob `sched_lock` e chamando reap diferido que solta/re-adquire o
     lock, `:197-239`). O tick não chama `sched_reap_zombies` — ele apenas move
     tarefas `TASK_DEAD` para esses slots.
   - No tick (`:1435-1465`): para cada `TASK_DEAD` não corrente e fora de runq, se
     `ZOMBIE_N < ZOMBIE_SLOTS` (`< 8`) copia `cr3` e `stack_base` para os arrays
     globais, seta `state = TASK_ZOMBIE` e **zera `TASKS[i].cr3` e
     `TASKS[i].stack_base`** (`:1452-1463`). Se `ZOMBIE_N == 8`, a tarefa fica em
     `TASK_DEAD` até próximo tick (`:1465`).
   - Consequência: sem novos spawns (`sched_spawn_user`), os até 8 conjuntos
     `cr3`/`kstack` nos slots globais não são liberados por esse caminho, e
     tarefas que excederam 8 mortas ficam `TASK_DEAD` — estado que `sched_waitpid`
     **não reconhece** como colhível (só casa `TASK_ZOMBIE` em `:2764`).
2. **Conflito entre `sched_waitpid` e os slots globais de zumbi:**
   - `sched_waitpid` (`:2741-2811`) procura `TASK_ZOMBIE` e lê
     `reap_cr3 = TASKS[i].cr3` (`:2769`) e `reap_base = TASKS[i].stack_base`
     (`:2770`) — **que o tick já zerou** ao mover para `ZOMBIE_CR3[zn]` /
     `ZOMBIE_STACK_BASE[zn]` (`:1461-1462`).
   - Assim `waitpid` sai para fora do lock e **não libera nem kstack nem PML4**
     (testes `!reap_base.is_null()` e `reap_cr3 != 0` falham em `:2790, 2795`),
     mas já **zerou o slot inteiro** com `TASKS[i] = Task::ZERO` em `:2774` — o
     que torna o índice `i` elegível para reutilização por `alloc_task` por outro
     spawn (incluindo kernel threads via `sched_spawn`).
   - Entretanto `ZOMBIE_IDX[zn]` continua guardando o índice antigo `ti = i` (e
     `ZOMBIE_CR3`/`ZOMBIE_STACK_BASE` guardam os recursos originais). Quando mais
     tarde `sched_spawn_user` chamar `sched_reap_zombies` (`:1997`), este libera
     os recursos originais (`cr3` e kstack em `:222-229`, correto e uma vez) e
     então executa **`TASKS[ti] = Task::ZERO`** (`:237`) usando o índice salvo —
     podendo **sobrescrever com zeros o `Task` de uma tarefa viva diferente que
     ocupou aquele slot `ti` nesse intervalo**.
3. **Efeito colateral relacionado ao formato apenas indireto:** os self-respawns
   atuais de apps GUI (`gputest`/`web`/`terminal` spawnando cópia de si e saindo
   logo em seguida) aumentam a taxa de mortes/spawns e alimentam o cenário acima.
   O `.txe` reduz custo de load e prepara metadado `GUI`, mas **não corrige o
   scheduler**. O ticket urgente T-ZOMBIE (M) deve revisar `sched_reap_zombies`,
   o preenchimento dos slots no tick e `sched_waitpid` para ter uma única dona da
   liberação e nunca reutilizar índice de `Task` zerado previamente (escopo de
   detalhe de implementação pertence a esse ticket separado).

### 9.3 Sinais e tratamento de exceções

- Hoje não há entrega de sinais POSIX a handlers de usuário: `#PF` não atendido
  por `sched_user_demand_grow` (`idt.rs:697-711`) e demais exceções de usuário
  (`#UD`, `#GP`, etc., `:776+`) apenas logam e chamam `sched_kill_current(128 +
  int_no)` matando a tarefa.
- Não existem `sigaction`/`sigprocmask`/`sigreturn`, handlers registrados nem
  core dumps. `.txe` não carrega tabela de handlers de sinal e o formato não
  resolve isso; exigiria subsistema de sinais no kernel + trampolim em `rt`.

### 9.4 Stdio, pipes e shell de terminal

- Saída de "console" hoje é serial global: syscall 1 escreve via `serial::swrite`
  (`syscall.rs:1141-1159`). `Task` tem tabela de `fds` para arquivos VFS
  (ex.: `sched_fd_stat` em `sched.rs:3158`), mas não há `stdout`/`stderr` por
  processo ligados a um PTY/terminal.
- `TXE_FLAG_NO_WINDOW` expressa intenção de não abrir janela, **não** cria PTY
  nem conecta pipes.
- O `terminal` atual **não executa binários arbitrários por linha de comando**:
  seus comandos são builtins hardcoded (`brilho`, `poweroff`, `gputest` via
  syscall 47 em `terminal/src/main.rs:2202-2213`, `ping`, etc.) e terminam em
  `"comando nao encontrado"` (`:2219-2224`); `PATH` (`:2416`) é apenas uma string
  em `env_set`. Ter um shell que resolve `PATH`, faz fork+exec/spawn de `.txe` com
  pipes e redirecionamento é projeto próprio (G), ortogonal a `.txe`.

### 9.5 Ownership de janelas e raças SMP em launch GUI

- O formato fornece `GUI`, `win_w`/`win_h`, `win_min_*` e `name`, mas **não**
  corrige sozinho a corrida de propriedade da janela:
  - `sched_spawn_user` enfileira a tarefa (`TASK_READY` + `rq_push` em
    `sched.rs:2061, 2121`) antes de `proc_exec_tid` retornar e syscall 47 chamar
    `win_attach_slot` (`syscall.rs:2006` → `:2024`).
  - `win_current()` (`syscall.rs:551-569`) recorre ao slot global mutável
    `PENDING_WIN_SLOT` e o entrega a quem chamar primeiro (`:558-565`) — e
    `sys_fb_info` (syscall 10, chamada dentro de loops de render como
    `calculadora/src/main.rs:206`) também chama `win_current()`
    (`syscall.rs:1184`), podendo reclamar janela pendente de outro spawn.
  - Se app lê `sys_fb_info` sem janela vinculada, recebe `w`/`h` da tela
    (`syscall.rs:1194-1195`) em vez do cliente da janela.
- Por isso a v1 mantém os self-respawns durante a renomeação e deixa a correção
  estrutural para o ticket **T5** (G).

### 9.6 RAM física de BSS (`web`) e interação com `mmap`

- `.txe` v1 tira o BSS do arquivo (arquivo continua pequeno — 352 KiB de corpo
  para `web`) e reduz shootdowns em ~60x com mapeamento em blocos, mas **mapeia
  BSS eager** (decisão v1): a pegada física de ~115,5 MiB de BSS de `web` (mais
  resto da imagem), ~27,3 MiB de `txserver` e ~5 MiB de `player` **continua a
  mesma em RAM por instância** (QEMU roda com `-m 2G` por padrão em
  `scripts/run-qemu-disk.sh:16`). Em hardware com pouca RAM, múltiplas instâncias
  de `web` continuam podendo pressionar o PMM.
- **Por que lazy-BSS ficou fora da v1 (interação real com `mmap`):**
  - `vmm_map_anon` procura faixas livres em `[MMAP_BASE, MMAP_END)` =
    `[64 MiB, 256 MiB)` (`vmm.rs:658-659`) checando apenas `user_pt_present`
    (`vmm.rs:799-810`), e `anon_region_reserved` (`:726-736`) só protege a arena
    FX e `>= 0x4000_0000` — **não protege BSS nem imagem**.
  - Com BSS eager (como hoje), as páginas de BSS já estão presentes e `mmap` as
    pula (como `web` tem BSS até ~132 MiB, sobram `[~132, 256)` MiB para `mmap`,
    que hoje é o comportamento existente).
  - Se fôssemos lazy-BSS sem mudar `mmap`, páginas ainda não tocadas dentro do
    BSS de `web` entre 64 e 132 MiB estariam "não presentes" e `vmm_map_anon`
    poderia mapear ali páginas anônimas — sobrepondo endereços virtuais de BSS.
    Lazy-BSS futuro exige antes: (1) `anon_region_reserved` conhecer/excluir o
    intervalo de BSS da tarefa (ou layout de `MMAP_BASE` fora do BSS), (2)
    `sched_user_demand_grow` só mapear quando a página estiver ausente (T4) e
    mapear `demand_bss` com `FLAG_NX` (hoje falta `FLAG_NX` em `sched.rs:3230`).

### 9.7 Bibliotecas compartilhadas / PIE / isolamento de privilégio

- `.txe` v1 não oferece linkagem dinâmica (`dlopen`/`.so`), PIE ou ASLR. É um
  executável estático `no_std` de base fixa, como os ELFs atuais. Trocar por PIE
  exigiria mecanismo de realocação no kernel (estilo RTAB) e `load_base` variável
  — escolha consciente da v1 pelo runtime simplicíssimo.
- Flags do header não substituem controle de acesso do kernel: além da regra
  anti-escalonamento de `GFX_SERVER` (seção 3.4), papéis como shell
  (`SC_SHELL_REGISTER`, syscall 129) continuam regidos pelos mecanismos próprios
  do kernel (hoje registro por syscall, ex.: `trixiesell/src/main.rs:923-945`).
