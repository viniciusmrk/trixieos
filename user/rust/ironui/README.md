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

## Próximos módulos (evolução)
- `window`: criação/mapa de janela + present
- `widgets`: botão, input, lista, checkbox
- `layout`: linhas/colunas simples
- `net/http`: cliente HTTP/HTTPS reutilizável (extraído do Web)
- `fs`: helpers de arquivo/cache
