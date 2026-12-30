//! Runtime de entrada minimo (rt0) compartilhado para apps IronUI (`no_std`, x86_64, sem alocacao).
//!
//! # Contrato da stack inicial do kernel TrixieOS (P1-C2)
//! O kernel monta a stack em `proc_exec_tid` (`kernel/rust/kbase/src/syscall.rs`) e entra em
//! ring3 via `iretq` com registradores gerais zerados, `DF=0` e `RSP % 16 == 0`:
//!
//! ```text
//! [RSP +  0] = 0                      (sentinela de retorno — NAO eh argc!)
//! [RSP +  8] = argc                   (u64; hoje o kernel garante argc >= 1 e <= 16)
//! [RSP + 16] = argv[0]                (*const u8: C-string NUL-terminada)
//! ...
//! [RSP + 16 + 8*(argc-1)] = argv[argc-1]
//! [RSP + 16 + 8*argc]     = NULL      (terminador de argv)
//! [RSP + 24 + 8*argc]     = NULL      (envp vazio / terminador)
//! ```
//!
//! Diferenca crucial para o SysV/Linux tradicional: aqui `[RSP]` eh uma sentinela `0` (para que
//! um `ret` acidental faute em endereco 0), de modo que `argc` esta em `[RSP+8]` e `argv` comeca
//! em `[RSP+16]`. O rt0 le exatamente este layout (`sp[1]` = argc, `sp[2..]` = argv).
//!
//! As C-strings e o vetor de ponteiros ficam no topo da stack de usuario (64 KiB mapeados em
//! `0x8000_0000 - 64 KiB .. 0x8000_0000`), ACIMA do RSP inicial. Como os frames de pilha crescem
//! para enderecos menores, esses bytes nunca sao sobrescritos pela execucao normal do app; por
//! isso as fatias retornadas por [`args`]/[`argv_raw`] sao validas por `'static` (ate o processo sair).
//!
//! # Contrato de adocao (opt-in, sem alocacao e sem colisao de link)
//! A rlib `ironui` **NAO** define/exporta simbolo `_start`. Binarios que nao adotam continuam com
//! seu proprio `_start` forte e linkam exatamente como antes (inclusive sob fat LTO).
//!
//! Para adotar (migracao gradual, um app por vez):
//! 1. Remova o `#[no_mangle] pub extern "C" fn _start()` do app.
//! 2. Renomeie/mova o corpo para uma funcao Rust normal com assinatura
//!    `fn meu_main(args: &[&str]) -> i32` (ou `-> !`, que coage para `i32` automaticamente).
//!    `args` inclui `argv[0]` (path do programa) quando presente. Dentro de qualquer funcao do app
//!    tambem e' possivel chamar `ironui::args()` (ou `ironui::rt0::args()`).
//! 3. Declare `ironui::entry!(meu_main);` uma unica vez no `main.rs` do app (nao precisa de
//!    `Cargo.toml` nem de features extras).
//!
//! A macro [`crate::entry!`] expande **no crate do app**:
//! - um shim privado `extern "C" fn() -> i32` que chama `meu_main(args())`;
//! - um `_start` forte `#[unsafe(naked)]` (6 instrucoes) que salva o `RSP` inicial em `rsi`, alinha
//!   `rsp` a 16 bytes, carrega o endereco do shim em `rdi` e faz `call __rt0_boot` (`ud2` se retornar).
//!   O `call` empilha 8 bytes de endereco de retorno, entao `__rt0_boot` inicia com `RSP % 16 == 8`,
//!   exatamente como exige a ABI SysV AMD64 para uma funcao normal (prologo/SSE seguros).
//!
//! Se o entry do app retornar um codigo `i32` em vez de divergir, o rt0 termina o processo via
//! `sys_exit_code(code)`. Se `argv` contiver bytes nao-UTF8, o item correspondente em [`args`]
//! aparece como `""` (string vazia) — use [`argv_raw`] para acesso lossless aos ponteiros C.

use core::cell::UnsafeCell;
use core::slice;

/// Limite defensivo de argumentos guardados no estado do rt0 (kernel atual usa ate 16).
pub const MAX_ARGS: usize = 64;
/// Limite defensivo de bytes varridos por argumento ao procurar o NUL.
const MAX_ARG_BYTES: usize = 4096;

const NULL_U8: *const u8 = core::ptr::null();

struct ArgsStorage {
    argc: usize,
    strs: [&'static str; MAX_ARGS],
    ptrs: [*const u8; MAX_ARGS],
}

// Wrapper com UnsafeCell para evitar `static mut` (e o lint `static_mut_refs`).
// Invariante: escrito uma unica vez em `__rt0_boot` ANTES de chamar o entry do app;
// depois disso e' somente leitura (apps comuns sao single-threaded no startup).
struct SharedArgs(UnsafeCell<ArgsStorage>);
unsafe impl Sync for SharedArgs {}

static STORAGE: SharedArgs = SharedArgs(UnsafeCell::new(ArgsStorage {
    argc: 0,
    strs: [""; MAX_ARGS],
    ptrs: [NULL_U8; MAX_ARGS],
}));

/// Mede C-string sem criar fatia maior que o comprimento real (seguro perto de bordas de pagina).
unsafe fn cstr_bounded<'a>(p: *const u8) -> &'a [u8] {
    if p.is_null() {
        return &[];
    }
    let mut len = 0usize;
    while len < MAX_ARG_BYTES && unsafe { p.add(len).read() } != 0 {
        len += 1;
    }
    unsafe { slice::from_raw_parts(p, len) }
}

/// Parseia `argc`/`argv` da stack inicial do kernel. Sem heap e sem alocacao.
unsafe fn init_from_stack(sp: *const usize) {
    let storage = unsafe { &mut *STORAGE.0.get() };
    storage.argc = 0;
    if sp.is_null() || (sp as usize) & 7 != 0 {
        return;
    }
    let raw_argc = unsafe { sp.add(1).read() };
    let limit = raw_argc.min(MAX_ARGS as usize);
    let mut count = 0usize;
    for i in 0..limit {
        let p = unsafe { sp.add(2 + i).read() } as *const u8;
        if p.is_null() {
            // Terminador NULL de argv (ou ponteiro invalido): para por aqui.
            break;
        }
        let bytes = unsafe { cstr_bounded(p) };
        storage.strs[count] = core::str::from_utf8(bytes).unwrap_or("");
        storage.ptrs[count] = p;
        count += 1;
    }
    storage.argc = count;
}

/// Fatia `&[&str]` com os argumentos do processo (`args()[0]` = programa/`argv[0]`).
/// Disponivel dentro do entry do app e de qualquer funcao chamada por ele.
/// Argumentos nao-UTF8 aparecem como `""` (ver [`argv_raw`] para ponteiros brutos).
pub fn args() -> &'static [&'static str] {
    unsafe {
        let storage: &'static ArgsStorage = &*STORAGE.0.get();
        &storage.strs[..storage.argc]
    }
}

/// Ponteiros C (`*const u8`, NUL-terminados) originais de `argv[0..argc]`, sem conversao UTF-8.
pub fn argv_raw() -> &'static [*const u8] {
    unsafe {
        let storage: &'static ArgsStorage = &*STORAGE.0.get();
        &storage.ptrs[..storage.argc]
    }
}

/// Numero de argumentos (`args().len()`).
pub fn argc() -> usize {
    unsafe { (*STORAGE.0.get()).argc }
}

/// Bootstrap Rust chamado pelo `_start` naked gerado por [`crate::entry!`].
/// Recebe o shim do app em `rdi` e o RSP inicial capturado em `rsi` (convencao SysV).
#[doc(hidden)]
#[no_mangle]
pub unsafe extern "C" fn __rt0_boot(entry: extern "C" fn() -> i32, sp: *const usize) -> ! {
    unsafe { init_from_stack(sp) };
    let code = entry();
    unsafe { crate::sys_exit_code(code as i64) }
}

/// Registra o ponto de entrada do app usando o rt0 compartilhado da IronUI (P1-C2).
///
/// Uso no `main.rs` do app (`#![no_main]`):
/// ```ignore
/// fn app_main(args: &[&str]) -> ! { // ou `-> i32` para exit code
///     // args[0] = argv[0]; args.get(1) = argumento opcional...
///     loop { ironui::sys_sleep(1000); }
/// }
/// ironui::entry!(app_main);
/// ```
///
/// Expande no crate do app para um `_start` forte naked + shim privado, portanto **so** apps que
/// invocam a macro tem `_start` definido por este mecanismo (zero colisao com apps nao migrados).
#[macro_export]
macro_rules! entry {
    ($app_main:path) => {
        #[doc(hidden)]
        extern "C" fn __ironui_rt0_call_main() -> i32 {
            $app_main($crate::rt0::args())
        }

        #[unsafe(naked)]
        #[no_mangle]
        pub extern "C" fn _start() -> ! {
            core::arch::naked_asm!(
                "lea rdi, [rip + {app_entry}]",
                "mov rsi, rsp",
                "and rsp, -16",
                "call {boot}",
                "ud2",
                app_entry = sym __ironui_rt0_call_main,
                boot = sym $crate::rt0::__rt0_boot,
            );
        }
    };
}
