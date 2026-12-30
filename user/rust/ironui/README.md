# IronUI (framework base para apps TrixieOS)

Framework mínimo em Rust (`no_std`) para criar apps GUI no TrixieOS sem repetir boilerplate.

## O que já oferece
- Wrappers de syscall (`sc`, `sys_exit`, `sys_sleep`, `sys_fb_info`, `sys_get_event`)
- Tipos base: `FbInfo`, `Event`, `InputState` (mouse/teclado/clique)
- Helpers de UI: `draw_button`, `draw_label`, `lighten`
- Reexporta `trixie_irongfx` (`gfx`, `FxSurface`, `FxRect`)

## Como usar
No `Cargo.toml` do app:
```toml
[dependencies]
trixie-irongfx = { path = "../irongfx" }
ironui = { path = "../ironui" }
```

No `main.rs` (esqueleto):
```rust
#![no_std]
#![no_main]

use ironui::{gfx, Event, InputState, sys_sleep};

#[no_mangle]
pub extern "C" fn _start() -> ! {
    unsafe {
        // init gfx + map surface (seguir padrão do app / irongfx)
        let mut input = InputState::default();
        loop {
            input.poll();
            if input.key == 27 { ironui::sys_exit(); }
            // draw...
            input.end_frame();
            sys_sleep(16);
        }
    }
}
```

## Runtime de entrada compartilhado (rt0, opt-in — P1-C2)
Apps que quiserem usar o parsing comum de `argc`/`argv` (stack do kernel em `[RSP]=0`, `[RSP+8]=argc`, `[RSP+16..]=argv`)
podem remover seu `_start` próprio, definir `fn app_main(args: &[&str]) -> i32` (ou `-> !`) e declarar:
```rust
fn app_main(args: &[&str]) -> ! {
    if let Some(arquivo) = args.get(1) { /* abrir arquivo */ }
    loop { ironui::sys_sleep(1000); }
}
ironui::entry!(app_main);
```
A rlib `ironui` **não** exporta `_start`: a macro `ironui::entry!` gera o `_start` naked apenas no binário que adota,
sem colidir com apps não migrados nem exigir features no `Cargo.toml`. O rt0 também expõe `ironui::args()`,
`ironui::argc()` e `ironui::argv_raw()` (ponteiros C originais) sem alocação. Contrato completo em `src/rt0.rs`.

## Próximos módulos (evolução)
- `window`: criação/mapa de janela + present
- `widgets`: botão, input, lista, checkbox
- `layout`: linhas/colunas simples
- `net/http`: cliente HTTP/HTTPS reutilizável (extraído do Web)
- `fs`: helpers de arquivo/cache
