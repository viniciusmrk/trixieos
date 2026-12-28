use crate::gfx::{self, FxSurface};
use crate::{Rect, lighten};
use crate::theme;

pub struct Button<'a> {
    pub rect: Rect,
    pub label: &'a [u8],
    pub bg: u32,
    pub fg: u32,
}

impl<'a> Button<'a> {
    pub fn new(x:i32,y:i32,w:i32,h:i32,label:&'a [u8]) -> Self {
        Self{rect:Rect{x,y,w,h}, label, bg:theme::SURFACE2, fg:theme::TEXT}
    }
    pub unsafe fn draw(&self, desk:&mut FxSurface, hover:bool, pressed:bool) {
        // bg/fg personalizados sao respeitados: hover/pressed derivam de self.bg
        let mut bg = if hover { lighten(self.bg as i32, 18) as u32 } else { self.bg };
        if pressed { bg = lighten(self.bg as i32, -10) as u32; }
        // tokens semanticos: ACCENT no hover, COL_ACCENT_D no pressed
        let border = if pressed { theme::COL_ACCENT_D } else if hover { theme::ACCENT } else { theme::BORDER };
        gfx::fx_fill_rounded_border(desk, self.rect.x, self.rect.y, self.rect.w, self.rect.h, 8, bg, border);
        let mut buf=[0u8;64];
        let n=self.label.len().min(63);
        buf[..n].copy_from_slice(&self.label[..n]);
        buf[n]=0;
        // texto centralizado (estilo Win11), com folga minima de 4px
        let tw = crate::slen(&buf[..n]) as i32 * 8;
        let tx = self.rect.x + ((self.rect.w - tw) / 2).max(4);
        gfx::fx_text(desk, tx, self.rect.y + (self.rect.h-16)/2, buf.as_ptr(), self.fg, bg);
    }
    pub fn hit(&self, mx:i32,my:i32)->bool { self.rect.contains(mx,my) }
}
