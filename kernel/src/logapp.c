#include <kernel/logapp.h>
#include <kernel/drivers/video/basicgfx.h>
#include <kernel/drivers/gpu/igpu.h>
#include <kernel/serial.h>
#include <kernel/string.h>

/* Built-in in-kernel log app: renders serial_bootlog_data() (RAM), no disk. */
void log_app_render(uint32_t x, uint32_t y, uint32_t w, uint32_t h){
    if(w < 16 || h < 16) return;
    irongfx_set_clip(x, y, w, h);
    irongfx_fill_rect(x, y, w, h, 0x00101828);

    const char *data = serial_bootlog_data();
    uint32_t len = serial_bootlog_size();
    uint32_t maxlines = h / 16; if(maxlines==0) maxlines=1;
    int maxc = (int)(w - 8) / 8; if(maxc < 1) maxc = 1;

    /* count total lines, then skip to the tail */
    uint32_t total_lines=1; for(uint32_t i=0;i<len;++i) if(data[i]=='\n') ++total_lines;
    uint32_t skip = total_lines > maxlines ? total_lines - maxlines : 0;

    uint32_t off=0, line=0;
    while(off < len && line < skip){ if(data[off]=='\n') ++line; ++off; }

    uint32_t cy = y + 4;
    while(off <= len && cy + 16 <= y + h){
        char buf[256]; int bi=0;
        while(off < len && data[off]!='\n' && bi < 255){ buf[bi++]=data[off]; ++off; }
        if(off < len && data[off]=='\n') ++off;
        buf[bi]=0;
        if(bi > maxc) buf[maxc]=0;
        /* strip trailing CR */
        if(bi>0 && buf[bi-1]=='\r') buf[bi-1]=0;
        irongfx_draw_string(x + 4, cy, buf, 0x00CCFFCC, 0x00101828);
        cy += 16;
    }
    irongfx_reset_clip();
}

void log_app_register(void){ /* apps sao descobertos pelo compositor via /aplicativos */ }
