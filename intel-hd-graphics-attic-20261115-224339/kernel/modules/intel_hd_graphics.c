/* kernel/modules/intel_hd_graphics.c - modulo Intel HD Graphics Haswell (Gen7/7.5)
 *
 * Porta do driver Haswell para .mod: probe PCI, mapeia BAR0, identifica o
 * chip (GMD_ID), inicializa a engine 2D Blitter (BCS) com ring buffer
 * identity-mapped, roda self-test e, se passar, registra fill+blt_ready no
 * gfx2d via api->igpu_register. Qualquer falha -> fallback software. */
#include "../modules/abi.h"
#include "../kernel/include/types.h"
#include <stdarg.h>

static const kernel_api_t* api;

/* off_items da tabela de IDs: apenas Haswell (Desktop, ULT, Crystal Well) */
static const struct { uint16_t id; const char* nome; } haswell_ids[] = {
    { 0x0402, "Xeon E3 v3 / 4th Gen GT2" },
    { 0x0406, "Haswell GT1" },
    { 0x0412, "Xeon E3 v3 / 4th Gen GT2" },
    { 0x0416, "4th Gen Core GT2" },
    { 0x0A06, "Haswell-ULT GT1" },
    { 0x0A16, "Haswell-ULT GT2" },
    { 0x0A22, "Haswell-ULT GT2" },
    { 0x0A26, "Haswell-ULT GT1" },
    { 0x0A2A, "Haswell-ULT GT2" },
    { 0x0A2E, "Haswell-ULT GT2" },
    { 0x0D12, "Crystal Well GT2" },
    { 0x0D16, "Crystal Well GT2" },
    { 0x0D22, "Crystal Well Iris Pro 5200" },
    { 0x0D26, "Crystal Well GT2" },
    { 0x0D36, "Crystal Well GT3" },
};

/* ====== mini snprintf (use apenas este arquivo) ====== */
static void mod_strcpy(char* d, const char* s) { while (*s) *d++ = *s++; *d = 0; }
static int  mod_strlen(const char* s) { const char* p = s; while (*p) p++; return (int)(p - s); }
static uint64_t mod_udiv(uint64_t n, uint64_t base, char* buf, int max, int alt_prefix, const char* prefix) {
    char tmp[32]; int i = 0;
    if (n == 0) tmp[i++] = '0';
    else while (n) { tmp[i++] = "0123456789abcdef"[n % base]; n /= base; }
    int j = 0;
    if (alt_prefix) { while (prefix[j]) buf[j] = prefix[j], j++; }
    while (i > 0) buf[j++] = tmp[--i];
    buf[j] = 0;
    return (uint64_t)j;
}
static int mod_snprintf(char* buf, int size, const char* fmt, ...) {
    va_list ap; va_start(ap, fmt);
    char* out = buf; char* end = buf + size - 1;
    int written = 0;
    const char* f = fmt;
    while (*f) {
        if (*f != '%') { if (out < end) *out++ = *f; f++; written++; continue; }
        f++;
        int zero = 0, width = 0;
        if (*f == '0') { zero = 1; f++; }
        while (*f >= '0' && *f <= '9') { width = width * 10 + (*f - '0'); f++; }
        int is_ll = 0;
        if (*f == 'l') { f++; if (*f == 'l') { f++; is_ll = 1; } }
        char spec = *f ? *f++ : 0;
        if (spec == '%') { if (out < end) *out++ = '%'; written++; continue; }
        if (spec == 's') {
            const char* s = va_arg(ap, const char*); if (!s) s = "(null)";
            while (*s) { if (out < end) *out++ = *s; s++; written++; }
            continue;
        }
        if (spec == 'c') { char c = (char)va_arg(ap, int); if (out < end) *out++ = c; written++; continue; }
        int neg = 0;
        unsigned long long v = 0;
        if (spec == 'd') { long long t = va_arg(ap, long long); if (t < 0) { neg = 1; v = (unsigned long long)(-t); } else v = (unsigned long long)t; }
        else if (spec == 'u') { v = is_ll ? va_arg(ap, unsigned long long) : (unsigned long long)va_arg(ap, unsigned int); }
        else if (spec == 'x' || spec == 'X') { v = is_ll ? va_arg(ap, unsigned long long) : (unsigned long long)va_arg(ap, unsigned int); }
        else { if (out < end) *out++ = '%'; written++; if (spec && out < end) *out++ = spec; written++; continue; }
        char tmp[32]; int k = 0;
        if (spec == 'x' || spec == 'X') {
            if (v == 0) tmp[k++] = '0';
            else while (v) { tmp[k++] = "0123456789abcdef"[v & 0xF]; v >>= 4; }
        } else {
            if (v == 0) tmp[k++] = '0';
            else while (v) { tmp[k++] = (char)('0' + (v % 10)); v /= 10; }
            if (neg) tmp[k++] = '-';
        }
        int pad = width - k;
        while (pad > 0) { if (out < end) *out++ = zero ? '0' : ' '; written++; pad--; }
        while (k > 0) { if (out < end) *out++ = tmp[--k]; written++; }
    }
    *out = 0;
    va_end(ap);
    return written;
}
static void serial_puts(const char* s) { api->serial_puts(s); }

/* ====== driver Haswell (na prática, igual ao intel_gfx.c) ====== */
static void igpu_save_log(void);   /* declarada antes do uso */
static void igpu_shout(const char *s);   /* declarada antes do uso */

typedef volatile uint32_t* BELT;
#define BCS_TAIL   0x22030
#define BCS_HEAD   0x22034
#define BCS_BASE   0x22038
#define BCS_CTL    0x2203C
#define GMD_ID     0x51000
#define RING_DW    4096
#define RING_BYTES (RING_DW * 4)

static volatile uint32_t* mmio = 0;
static uint64_t mmio_phys = 0;
static int igpu_found = 0;
static int blt_ok = 0;
static int blt_dead = 0;
static uint32_t blt_tail_off = 0;
static int gpu_bus = -1, gpu_dev = -1, gpu_func = -1;
/* Ring e scratch no DRAM SYSTEM do kernel (bss) — NAO no stolen do BIOS
 * (onde vive o FB). O i915 sempre coloca o ring em system memory pinada.
 * O DRAM baixo do kernel (identity 0..64GB) e acessivel tanto pelo CPU
 * quanto pelo GPU (GTT slot 32768). */
static uint32_t ring_buf[4096] __attribute__((aligned(4096)));
static uint32_t scratch_buf[2048] __attribute__((aligned(4096)));
#define RING_PHYS      ((uint64_t)(uintptr_t)ring_buf)
#define SCRATCH_PHYS   ((uint64_t)(uintptr_t)scratch_buf)
#define RING_GTT_SLOT  32768
#define SCRATCH_GTT_SLOT (RING_GTT_SLOT + 1)
#define RING_GTT_ADDR  (RING_GTT_SLOT * 4096u)         /* 0x8000000 */
#define SCRATCH_GTT    (SCRATCH_GTT_SLOT * 4096u)      /* 0x8001000 */
#define RING_CPU_PTR   ((volatile uint32_t*)ring_buf)
#define SCRATCH_CPU_PTR ((uint32_t*)scratch_buf)

static uint32_t gtt_of_stolen(uint64_t phys) {
    /* retorna o GTT_OFFSET correspondente ao phys dos nossos buffers */
    if (phys == RING_PHYS) return RING_GTT_ADDR;
    if (phys == SCRATCH_PHYS) return SCRATCH_GTT;
    return 0;
}

static volatile uint32_t* gtt_entry(uint32_t idx);   /* fwd decl */

/* Registra uma pagina na GGTT (Gen7 PTE dword: [31:12]=phys[39:0], [3:1]=c,
 * [0]=valido). 0x3 = valido + LLC (mesmo padrao i915 SNB/IVB/HSW). Readback
 * confirma. Sem mapeamento GTT, o BCS pega page fault silenciosamente. */
static void gtt_map(uint32_t idx, uint64_t phys, uint32_t flags) {
    volatile uint32_t* r = gtt_entry(idx);
    *r = (uint32_t)(phys | flags);
    __asm__ volatile("sfence");
    __asm__ volatile("wbinvd");
    uint32_t v = *r;
    char bline[96];
    mod_snprintf(bline, sizeof(bline), "intel_hd: GTT[%u] <- 0x%08x (readback 0x%08x)\n", idx, (uint32_t)(phys | flags), v);
    serial_puts(bline);
}

static const char* id_nome(uint16_t id) {
    for (uint32_t i = 0; i < sizeof(haswell_ids) / sizeof(haswell_ids[0]); i++)
        if (haswell_ids[i].id == id) return haswell_ids[i].nome;
    return 0;
}

/* GGTT: entradas de 8 bytes em BAR0+2MB. Gen7: bit 0 = valid, bit 1 = snoop.
 * Endereco fisico direto em bits 12+ (pages < 4GB). Retorna 1 se a GGTT
 * aceitou o PTE (readback). */
static volatile uint32_t* gtt_entry(uint32_t idx) {
    return (volatile uint32_t*)((volatile uint8_t*)mmio + 0x200000u + (uint32_t)idx * 4u);
}
/* PTE Gen7 (1 dword/pagina): [31:12]=phys, [11]=c3, [10:4]=phys[38:32](0),
 * [3:1]=c[2:0], [0]=valid. flags: 0x1=valid UC; 0x5=WB LLC c=010. */
/* Forca o GT a sair do power-gate (Haswell: FORCEWAKE_MT em 0xA188). */
static void gt_forcewake(void) {
    volatile uint32_t* fw = (volatile uint32_t*)((volatile uint8_t*)mmio + 0xA188u);
    volatile uint32_t* ack = (volatile uint32_t*)((volatile uint8_t*)mmio + 0x130044u);
    uint32_t antes = *ack;
    /* Esrito do i915: libera apenas RENDER (bit 0) — dominio "Render&Midia" e o unico
     * dominio que o BCS do Haswell usa (RING blit vive no dominio de RENDER).
     * Nao escrever bit 1 (MEDIA) em HSW: o i915 nao liga.
     * Convencao mascarada: value_upper(1)|mask_lower(0x0001) = 0x00010001 */
    *fw = 0x00010001u;
    /* i915: posting_read do proprio reg para garantir propagacao antes seguinte */
    (void)*fw;
    uint32_t v = 0;
    for (int i = 0; i < 1000000; i++) {
        v = *ack;
        if ((v & 0x1u) == 0x1u) break;   /* render acordado */
        __asm__ volatile("pause");
    }
    char bline[96];
    mod_snprintf(bline, sizeof(bline), "intel_hd: FORCEWAKE ack(antes=0x%x depois=0x%x)\n", antes, v);
    serial_puts(bline);
    igpu_shout("[F2] igpu: render acordado (bit0) \n");
}
static int igpu_blt_ready(void) { return (igpu_found && blt_ok && !blt_dead) ? 1 : 0; }
static volatile uint32_t* reg(uint32_t off) { return (volatile uint32_t*)((volatile uint8_t*)mmio + off); }

static void blt_reset_ring(void) {
    blt_tail_off = 0;
    for (uint32_t i = 0; i < RING_DW; i++) RING_CPU_PTR[i] = 0;
}

static void ring_dump(const char* tag) {
    char bline[96];
    mod_snprintf(bline, sizeof bline, "intel_hd: %s ring[0]=0x%08x ring[1]=0x%08x ring[2]=0x%08x ring[3]=0x%08x\n",
                 tag, RING_CPU_PTR[0], RING_CPU_PTR[1], RING_CPU_PTR[2], RING_CPU_PTR[3]);
    serial_puts(bline);
    mod_snprintf(bline, sizeof bline, "intel_hd: %s ring[4]=0x%08x ring[5]=0x%08x ring[6]=0x%08x ring[7]=0x%08x\n",
                 tag, RING_CPU_PTR[4], RING_CPU_PTR[5], RING_CPU_PTR[6], RING_CPU_PTR[7]);
    serial_puts(bline);
}

static void blt_submit(const uint32_t* dws, uint32_t n) {
    for (uint32_t i = 0; i < n; i++) {
        RING_CPU_PTR[blt_tail_off] = dws[i];
        blt_tail_off = (blt_tail_off + 1u) & (RING_DW - 1u);
    }
    __sync_synchronize();
    ring_dump("post");
    __asm__ volatile("wbinvd");
    *(volatile uint32_t*)((volatile uint8_t*)mmio + BCS_TAIL) = blt_tail_off * 4u;
}

static int blt_wait(uint32_t tail_target, uint32_t timeout) {
    igpu_shout("[P] igpu-sH: blt_wait enter\n");
    uint32_t before = *(volatile uint32_t*)((volatile uint8_t*)mmio + BCS_HEAD);
    char bline[96];
    mod_snprintf(bline, sizeof bline, "intel_hd: BCS HEAD antes=0x%x target=0x%x\n", before, tail_target);
    serial_puts(bline);
    igpu_shout("[Q] igpu-sI: BCS HEAD read\n");
    for (uint32_t i = 0; i < timeout; i++) {
        uint32_t head = *(volatile uint32_t*)((volatile uint8_t*)mmio + BCS_HEAD);
        if ((head & ~0x7u) == (tail_target & ~0x7u)) {
            mod_snprintf(bline, sizeof bline, "intel_hd: BCS HEAD depois=0x%x\n", head);
            serial_puts(bline);
            return 1;
        }
        __asm__ volatile("pause");
    }
    uint32_t after = *(volatile uint32_t*)((volatile uint8_t*)mmio + BCS_HEAD);
    mod_snprintf(bline, sizeof bline, "intel_hd: BCS HEAD timeout=0x%x\n", after);
    serial_puts(bline);
    return 0;
}

static int blt_fill(uint64_t dst_phys, uint32_t pitch, int x, int y, int w, int h, uint32_t cor) {
    uint32_t d0 = (2u << 29) | (0x50u << 22) | 0x300000u | 0x4u;
    uint32_t d1 = ((pitch / 4u) & 0xffffu) | (0xF0u << 16) | (1u << 24) | (1u << 25);
    uint32_t d2 = ((uint32_t)y << 16) | (uint32_t)x;
    uint32_t d3 = ((uint32_t)(y + h) << 16) | (uint32_t)(x + w);
    uint32_t d4 = gtt_of_stolen(dst_phys) + (uint32_t)y * pitch + (uint32_t)x * 4u;
    uint32_t d5 = cor;
    uint32_t tail = (blt_tail_off + 6) & (RING_DW - 1u);
    blt_submit((uint32_t[]){ d0, d1, d2, d3, d4, d5 }, 6);
    if (!blt_wait(tail * 4u, 5000000u)) { blt_dead = 1; return -1; }
    __asm__ volatile("wbinvd");
    return 0;
}

static int blt_copy(uint64_t dst_phys, uint32_t dst_pitch, int dx, int dy,
                    uint64_t src_phys, uint32_t src_pitch, int sx, int sy, int w, int h) {
    uint32_t d0 = (2u << 29) | (0x53u << 22) | 6u | 0x300000u;
    uint32_t d1 = ((dst_pitch / 4u) & 0xffffu) | (0xCCu << 16) | (1u << 24) | (1u << 25);
    uint32_t d2 = ((uint32_t)dy << 16) | (uint32_t)dx;
    uint32_t d3 = ((uint32_t)(dy + h) << 16) | (uint32_t)(dx + w);
    uint32_t d4 = gtt_of_stolen(dst_phys) + (uint32_t)dy * dst_pitch + (uint32_t)dx * 4u;
    uint32_t d5 = ((uint32_t)sy << 16) | (uint32_t)sx;
    uint32_t d6 = (src_pitch / 4u) & 0xffffu;
    uint32_t d7 = gtt_of_stolen(src_phys);
    uint32_t tail = (blt_tail_off + 8) & (RING_DW - 1u);
    blt_submit((uint32_t[]){ d0, d1, d2, d3, d4, d5, d6, d7 }, 8);
    if (!blt_wait(tail * 4u, 5000000u)) { blt_dead = 1; return -1; }
    __asm__ volatile("wbinvd");
    return 0;
}

/* auto-teste: devolve a fase que falhou para o erro ir ao log */
#define SELFTEST_FILL_TIMEOUT   -1
#define SELFTEST_FILL_VERIFY    -2
#define SELFTEST_FILL_EXTRA     -3
#define SELFTEST_COPY_TIMEOUT   -4
#define SELFTEST_COPY_VERIFY    -5
#define SELFTEST_COPY_DEST      -6
static int self_test(void) {
    volatile uint32_t* scratch = SCRATCH_CPU_PTR;
    for (uint32_t i = 0; i < 2048u; i++) scratch[i] = 0;
    __asm__ volatile("sfence");    /* disciplina os stores WC: drena para DRAM */
    ring_dump("pre-fill");
    igpu_shout("[M] igpu-sD: submit fill\n");
    if (blt_fill(SCRATCH_PHYS, 64, 0, 0, 16, 16, 0xDEADBEEF) != 0) {
        igpu_shout("[N] igpu-sE: fill FALHOU\n");
        return SELFTEST_FILL_TIMEOUT;
    }
    igpu_shout("[N] igpu-sE: fill OK\n");
    /* força o CPU a enxergar as escritas da GPU (apertura WC/aperture) */
    __asm__ volatile("wbinvd");
    igpu_shout("[P1] igpu-s7: scratch check\n");
    igpu_shout("[P1a] igpu-s7: enter scratch block\n");
    {
        char bline[512];   /* a linha de 16 argumentos %08x passa de 128 */
        uint32_t nz = 0, first_nz = 0xFFFFFFFFu;
        for (uint32_t i = 0; i < 2048u; i++) if (scratch[i] != 0) { nz++; if (first_nz == 0xFFFFFFFFu) first_nz = i; }
        igpu_shout("[s1] igpu-s7: scratch loop done (nonzeros=");
        char numbuf[24];
        mod_snprintf(numbuf, sizeof(numbuf), "%u", nz);
        igpu_shout(numbuf);
        igpu_shout(")\n");
        mod_snprintf(bline, sizeof(bline), "intel_hd: scratch nonzeros=%u first_nz=%u\n", nz, first_nz);
        igpu_shout("[s2] igpu-s7: snprintf1 ok\n");
        serial_puts(bline);
        for (int row = 0; row < 16; row++) {
            uint32_t rz = 0;
            for (int col = 0; col < 16; col++) if (scratch[row * 16 + col]) rz++;
            char rb[40];
            mod_snprintf(rb, sizeof(rb), "video: scratch row[%d] nz=%u\n", row, rz);
            serial_puts(rb);
        }
        igpu_shout("[s3] igpu-s7: serial_puts1 ok\n");
        mod_snprintf(bline, sizeof(bline), "intel_hd: scratch[8..23]=%08x %08x %08x %08x %08x %08x %08x %08x %08x %08x %08x %08x %08x %08x %08x %08x\n",
                     scratch[8], scratch[9], scratch[10], scratch[11], scratch[12], scratch[13], scratch[14], scratch[15],
                     scratch[16], scratch[17], scratch[18], scratch[19], scratch[20], scratch[21], scratch[22], scratch[23]);
        serial_puts(bline);
        mod_snprintf(bline, sizeof(bline), "intel_hd: scratch[2040..2047]=%08x %08x %08x %08x %08x %08x %08x %08x\n",
                     scratch[2040], scratch[2041], scratch[2042], scratch[2043], scratch[2044], scratch[2045], scratch[2046], scratch[2047]);
        serial_puts(bline);
    }
    igpu_shout("[P1c] igpu-s8: scratch loop done\n");
    igpu_shout("[P2] igpu-s8: scratch dump ok\n");
    igpu_save_log();
    for (int y = 0; y < 16; y++)
        for (int x = 0; x < 16; x++)
            if (scratch[y * 16 + x] != 0xDEADBEEFu) return SELFTEST_FILL_VERIFY;
    for (int i = 16; i < 256; i++)
        if (scratch[i] != 0) return SELFTEST_FILL_EXTRA;
    igpu_shout("[P3] igpu-s9: second fill\n");
    __asm__ volatile("wbinvd");
    for (uint32_t i = 0; i < 2048u; i++) scratch[i] = 0;
    __asm__ volatile("sfence");    /* drena WC stores antes do GPU preencher de novo */
    __asm__ volatile("wbinvd");
    if (blt_fill(SCRATCH_PHYS, 64, 0, 0, 16, 16, 0x11223344) != 0) {
        igpu_shout("[P4] igpu-sA: fill2 FALHOU\n");
        return SELFTEST_FILL_TIMEOUT;
    }
    igpu_shout("[P4] igpu-sA: fill2 OK\n");
    if (blt_copy(SCRATCH_PHYS, 64, 32, 0,
                 SCRATCH_PHYS, 64, 0, 0, 16, 16) != 0) return SELFTEST_COPY_TIMEOUT;
    for (int y = 0; y < 16; y++)
        for (int x = 32; x < 48; x++)
            if (scratch[y * 16 + x] != 0x11223344) return SELFTEST_COPY_VERIFY;
    return 0;
}

static int probe_pci(void) {
    for (uint16_t b = 0; b < 256; b++)
        for (uint8_t d = 0; d < 32; d++)
            for (uint8_t f = 0; f < 8; f++) {
                uint32_t id = api->pci_config_read(b, d, f, 0);
                if ((id & 0xFFFF) == 0xFFFF) continue;
                uint32_t cl = api->pci_config_read(b, d, f, 0x08);
                if (((cl >> 24) & 0xFF) != 0x03) continue;
                uint16_t vend = (uint16_t)(id & 0xFFFF), dev = (uint16_t)(id >> 16);
                const char* nome = (vend == 0x8086) ? id_nome(dev) : 0;
                if (!nome) continue;
                uint32_t bar0 = api->pci_config_read(b, d, f, 0x10);
                if ((bar0 & 0x6u) == 0x4u) {  /* 64-bit BAR */
                    uint32_t hi = api->pci_config_read(b, d, f, 0x14);
                    bar0 = (uint32_t)((uint64_t)hi << 32) | (bar0 & ~0x0Ful);
                } else {
                    bar0 = bar0 & ~0x0Fu;
                }
                if ((bar0 & ~0xFul) == 0) { serial_puts("intel_hd: BAR0 vazio\n"); return -1; }
                mmio = (volatile uint32_t*)(uintptr_t)(bar0 & ~0x0Ful);
                mmio_phys = bar0 & ~0x0Ful;
                char bline[128];
                uint32_t gmd = *(volatile uint32_t*)((volatile uint8_t*)mmio + GMD_ID);
                mod_snprintf(bline, sizeof(bline), "intel_hd: %s %02x:%02x.%d BAR0=0x%llx GMD_ID=0x%x\n",
                          nome, b, d, f, (unsigned long long)mmio_phys, gmd);
                serial_puts(bline);
                if (gmd == 0xFFFFFFFFu || gmd == 0) { serial_puts("intel_hd: MMIO invalido\n"); mmio = 0; return -1; }
                igpu_found = 1;
                gpu_bus = b; gpu_dev = d; gpu_func = f;
                return 0;
            }
    return -1;
}

static void dump_gtt(void) {
    /* GTTADR = BAR0 + 2MB (PRM); entradas de 8 bytes; leitura apenas */
    volatile uint32_t* g32 = (volatile uint32_t*)((uintptr_t)mmio + 0x200000);
    serial_puts("intel_hd: GTT dump (BAR0+2MB, 1 dword/pagina):\n");
    for (uint32_t i = 0; i < 24; i++) {
        uint32_t lo = g32[i];
        char bline[80];
        mod_snprintf(bline, sizeof(bline), "intel_hd: GTT[%u] = 0x%08x\n", i, lo);
        serial_puts(bline);
    }
}

static void scan_gtt_summary(void) {
    /* a maioria das entradas deve ser 0 (invalida) fora do stolen;
     * o BIOS pode ter mapeado tudo. Mapeamos a realidade. */
    uint32_t valid_cnt = 0, stolen_cnt = 0, outros_cnt = 0;
    for (uint32_t i = 0; i < 65536; i++) {
        uint32_t v = gtt_entry(i)[0];
        if (!(v & 1u)) continue;
        valid_cnt++;
        if ((v & 0xFFF00000u) == 0x9da00000u) stolen_cnt++;
        else outros_cnt++;
    }
    char bline[128];
    mod_snprintf(bline, sizeof(bline), "intel_hd: GTT validas=%u stolen=%u outras=%u\n", valid_cnt, stolen_cnt, outros_cnt);
    serial_puts(bline);

}

static void log_pci_config(void) {
    if (gpu_bus < 0) return;
    uint32_t ggc  = api->pci_config_read((uint8_t)gpu_bus, (uint8_t)gpu_dev, (uint8_t)gpu_func, 0x50);
    uint32_t bdsm = api->pci_config_read((uint8_t)gpu_bus, (uint8_t)gpu_dev, (uint8_t)gpu_func, 0x5C);
    uint32_t msac = api->pci_config_read((uint8_t)gpu_bus, (uint8_t)gpu_dev, (uint8_t)gpu_func, 0x62);
    uint32_t bar0lo = api->pci_config_read((uint8_t)gpu_bus, (uint8_t)gpu_dev, (uint8_t)gpu_func, 0x10);
    uint32_t bar0hi = api->pci_config_read((uint8_t)gpu_bus, (uint8_t)gpu_dev, (uint8_t)gpu_func, 0x14);
    uint32_t bar2lo = api->pci_config_read((uint8_t)gpu_bus, (uint8_t)gpu_dev, (uint8_t)gpu_func, 0x18);
    uint32_t bar2hi = api->pci_config_read((uint8_t)gpu_bus, (uint8_t)gpu_dev, (uint8_t)gpu_func, 0x1C);
    char bline[192];
    int gms = (int)((ggc >> 3) & 0x1F);
    int ggms = (int)((ggc >> 8) & 0x3);
    static const char* gms_str[] = {
        "0", "32", "64", "96", "128", "160", "192", "224", "256",
        "288", "320", "352", "384", "416", "448", "480", "512",
    };
    uint64_t bar0 = ((uint64_t)bar0hi << 32) | (bar0lo & ~0x0FULL);
    uint64_t bar2 = ((uint64_t)bar2hi << 32) | (bar2lo & ~0x0FULL);
    mod_snprintf(bline, sizeof(bline), "intel_hd: GGC=0x%x (GMS=%sMB GGMS=%dMB VAMEN=%d) BDSM=0x%x (stolen phys=0x%llx) MSAC=0x%x\n",
             (unsigned)ggc, (gms <= 0x10) ? gms_str[gms] : "512+", ggms, (int)((ggc >> 14) & 1),
             (unsigned)bdsm, (unsigned long long)(bdsm & 0xFFF00000u), (unsigned)msac);
    serial_puts(bline);
    mod_snprintf(bline, sizeof(bline), "intel_hd: BAR0(GTTMMADR)=0x%llx BAR2(aperture)=0x%llx\n",
             (unsigned long long)bar0, (unsigned long long)bar2);
    serial_puts(bline);
    uint32_t bgsm_mmio = *(volatile uint32_t*)((volatile uint8_t*)mmio + 0x108100);
    mod_snprintf(bline, sizeof(bline), "intel_hd: BGSM(mmio 0x108100)=0x%x (GTT stolen phys=0x%llx)\n",
             (unsigned)bgsm_mmio, (unsigned long long)(bgsm_mmio & 0xFFF00000u));
    serial_puts(bline);
}

static int igpu_fill_rect(int x, int y, int w, int h, uint32_t cor, uint64_t dst_phys, uint32_t pitch);
/* Self-test wrapper: executa self_test e ajusta o registro do Blitter
 * de acordo. 0 (sucesso) continua; !=0 (falha) cai para fallback software. */
static int self_test_path(void) {
    int st = self_test();
    if (st == 0) {
        blt_ok = 1;
        serial_puts("intel_hd: Blitter 2D OK (fill+copy verificados); aceleracao ativa\n");
        return 0;
    }
    {
        char bline[160];
        const char* causa =
            st == SELFTEST_FILL_TIMEOUT ? "GPU nao executou o FILL (timeout no BCS)"
          : st == SELFTEST_FILL_VERIFY   ? "FILL nao gravou os pixels"
          : st == SELFTEST_FILL_EXTRA    ? "FILL escreveu fora da regiao"
          : st == SELFTEST_COPY_TIMEOUT  ? "GPU nao executou o COPY (timeout no BCS)"
          : st == SELFTEST_COPY_VERIFY   ? "COPY nao gravou os pixels"
          : "falha desconhecida";
        mod_snprintf(bline, sizeof(bline), "intel_hd: Blitter 2D FALHOU: %s (st=%d); fallback software\n", causa, st);
        serial_puts(bline);
    }
    {
        volatile uint32_t* gm = (volatile uint32_t*)((volatile uint8_t*)mmio + 0x0229Cu);
        *gm = 0x02000200u;   /* restaura PPGTT ao estado BIOS */
        serial_puts("intel_hd: GFX_MODE restaurado (PPGTT on) para fallback\n");
        igpu_save_log();
    }
    return -1;
}

static int igpu_iniciar_full(void) {
    if (probe_pci() != 0) { serial_puts("intel_hd: nenhuma Intel HD Graphics Haswell achada\n"); igpu_save_log(); return -1; }
    igpu_shout("[A] igpu: probe ok\n");
    igpu_save_log();
    log_pci_config();
    igpu_shout("[B] igpu: pci_config ok\n");
    igpu_save_log();
    dump_gtt();
    igpu_shout("[C] igpu: gtt dumped\n");
    igpu_save_log();
    scan_gtt_summary();
    igpu_shout("[D] igpu: gtt scan ok\n");
    igpu_save_log();

    /* registra anel e scratch na GGTT antes de tocar no GPU */
    gtt_map(RING_GTT_SLOT, RING_PHYS, 0x3u);
    gtt_map(SCRATCH_GTT_SLOT, SCRATCH_PHYS, 0x3u);
    {
        uint32_t e768 = gtt_entry((uint32_t)(RING_GTT_ADDR >> 12))[0],
                 e1024 = gtt_entry((uint32_t)(SCRATCH_GTT >> 12))[0];
        char bline[160];
        mod_snprintf(bline, sizeof(bline), "intel_hd: GTT[%u]=0x%08x (anel phys 0x%x) GTT[%u]=0x%08x (scratch phys 0x%x)\n",
                     (uint32_t)(RING_GTT_ADDR >> 12), e768, (uint32_t)RING_PHYS,
                     (uint32_t)(SCRATCH_GTT >> 12), e1024, (uint32_t)SCRATCH_PHYS);
        serial_puts(bline);
    }
    /* sanidade: GTT mapeado? */
    {
        uint32_t e768 = gtt_entry((uint32_t)(RING_GTT_ADDR >> 12))[0],
                 e1024 = gtt_entry((uint32_t)(SCRATCH_GTT >> 12))[0];
        if (!(e768 & 1u) || !(e1024 & 1u)) {
            char bline[160];
            mod_snprintf(bline, sizeof(bline),
                         "intel_hd: GTT[%u]=0x%08x GTT[%u]=0x%08x (paginas nao mapeadas); BCS NAO ativado\n",
                         (uint32_t)(RING_GTT_ADDR >> 12), e768, (uint32_t)(SCRATCH_GTT >> 12), e1024);
            serial_puts(bline);
            return 0;
        }
    }
    igpu_shout("[E] igpu: guard ok (GTT[4096]/GTT[4097] validas)\n");
    igpu_save_log();

    /* GFX_MODE diagnostico + desl desativa PPGTT (anel via GGTT linear) */
    {
        volatile uint32_t* gm = (volatile uint32_t*)((volatile uint8_t*)mmio + 0x0229Cu);
        uint32_t g = *gm;
        char bline[96];
        mod_snprintf(bline, sizeof(bline), "intel_hd: GFX_MODE antes = 0x%x\n", g);
        serial_puts(bline);
        igpu_save_log();
        *gm = 0x02000000u;   /* mask bit 25 (bit 9) + clear = PPGTT off */
        g = *gm;
        mod_snprintf(bline, sizeof(bline), "intel_hd: GFX_MODE depois = 0x%x (bit9=%d)\n", g, (g >> 9) & 1u);
        serial_puts(bline);
        igpu_save_log();
    }
    gt_forcewake();
    igpu_shout("[F] igpu: forcewake ok\n");
    igpu_save_log();

    /* === sequencia espelhada do i915: stop_ring + ring start === */
    {
        volatile uint32_t* mmio8 = (volatile uint32_t*)((volatile uint8_t*)mmio);
        unsigned int i;

        /* stop_ring: sincroniza HEAD←TAIL e deshabilita o ring */
        serial_puts("intel_hd: dbg-S1 stop_ring...\n");
        mmio8[BCS_HEAD / 4u] = mmio8[BCS_TAIL / 4u];     /* drena/peek */
        (void)mmio8[BCS_HEAD / 4u];                      /* posting read */
        serial_puts("intel_hd: dbg-S2 HEAD=TAIL ok\n");
        mmio8[BCS_CTL / 4u]  = 0u;                       /* disable */
        (void)mmio8[BCS_CTL / 4u];                       /* posting read */
        serial_puts("intel_hd: dbg-S3 CTL=0 ok\n");
        mmio8[BCS_HEAD / 4u] = 0u;                       /* reset */
        mmio8[BCS_TAIL / 4u] = 0u;                       /* reset */
        (void)mmio8[BCS_HEAD / 4u];                      /* posting read */
        serial_puts("intel_hd: dbg-S4 HEAD/TAIL=0 ok\n");

        /* zera o ring (na aperture, WC; drena para DRAM) */
        serial_puts("intel_hd: dbg-S5 memset 16K do anel (aperture)...\n");
        for (volatile uint32_t j = 0; j < RING_DW; j++) RING_CPU_PTR[j] = 0;
        serial_puts("intel_hd: dbg-S6 memset 16K concluido\n");

        /* drena stores */
        __asm__ volatile("wbinvd");
        __asm__ volatile("sfence");
        serial_puts("intel_hd: dbg-S7 wbinvd+sfence ok\n");

        /* RING_START ← ring ggtt offset; espera HW aceitar HEAD */
        serial_puts("intel_hd: dbg-S8 BCS_BASE...\n");
        mmio8[BCS_BASE / 4u] = RING_GTT_ADDR;
        (void)mmio8[BCS_BASE / 4u];                      /* posting read */
        serial_puts("intel_hd: dbg-S9 BASE ok\n");
        {
            unsigned int ok = 0;
            for (i = 0; i < 1000000; i++) {
                mmio8[BCS_HEAD / 4u] = 0u;
                if (mmio8[BCS_HEAD / 4u] == 0u) { ok = 1; break; }
                __asm__ volatile("pause");
            }
            if (!ok) {
                serial_puts("intel_hd: HW nao confirmou RING_HEAD apos writen (timeout); fallback\n");
                goto ring_init_fail;
            }
        }
        serial_puts("intel_hd: dbg-S10 HEAD ok\n");
        /* RING_TAIL ← ring->head (0); verifica HEAD==TAIL */
        mmio8[BCS_TAIL / 4u] = 0u;
        (void)mmio8[BCS_TAIL / 4u];                      /* posting read */
        serial_puts("intel_hd: dbg-S11 TAIL ok\n");
        if (mmio8[BCS_HEAD / 4u] != mmio8[BCS_TAIL / 4u]) {
            serial_puts("intel_hd: HEAD!=TAIL apos reset; ring invalido\n");
            goto ring_init_fail;
        }
        /* RING_CTL ← size | RING_VALID; espera HW levantar RING_VALID */
        mmio8[BCS_CTL / 4u] = (((RING_BYTES / 4096u) - 1u) << 12) | 1u;
        {
            unsigned int ok = 0;
            for (i = 0; i < 5000000; i++) {
                if ((mmio8[BCS_CTL / 4u] & 1u) == 1u) { ok = 1; break; }
                __asm__ volatile("pause");
            }
            if (!ok) {
                serial_puts("intel_hd: HW nao levantou RING_VALID apos CTL writen (timeout); fallback\n");
                goto ring_init_fail;
            }
        }
        /* MI_MODE: limpa STOP_RING (bit 8, masked write) */
        /* RING_MI_MODE: limpa STOP_RING (bit 8, masked write) */
        mmio8[0x2209Cu / 4u] = (1u << 24);
        (void)mmio8[0x2209Cu / 4u];                      /* posting read */
        serial_puts("intel_hd: ring BCS alocado (sequencia i915-compatible)\n");
    }
    igpu_shout("[L] igpu: readback do BCS\n");
    {
        uint32_t b = *(volatile uint32_t*)((volatile uint8_t*)mmio + BCS_BASE);
        uint32_t h = *(volatile uint32_t*)((volatile uint8_t*)mmio + BCS_HEAD);
        uint32_t t = *(volatile uint32_t*)((volatile uint8_t*)mmio + BCS_TAIL);
        uint32_t c = *(volatile uint32_t*)((volatile uint8_t*)mmio + BCS_CTL);
        char bline[96];
        mod_snprintf(bline, sizeof(bline), "intel_hd: BCS readback BASE=0x%x HEAD=0x%x TAIL=0x%x CTL=0x%x\n", b, h, t, c);
        serial_puts(bline);
    }
    return self_test_path();

ring_init_fail:
    {
        volatile uint32_t* gm = (volatile uint32_t*)((volatile uint8_t*)mmio + 0x0229Cu);
        *gm = 0x02000200u;   /* restaura PPGTT ao estado BIOS */
        serial_puts("intel_hd: PPGTT restaurado (ring invalido)\n");
        igpu_save_log();
    }
    serial_puts("intel_hd: ring BCS nao inicializado; fallback software\n");
    igpu_save_log();
    return 0;
}

static int igpu_backlight_set(int percent);
static int igpu_backlight_get(void);

/* ====== VBT: descoberta via option ROM + parse (Degrau A, Fase 1) ======
 * Dados desta maquina (Haswell-ULT, painel eDP 1366x768 18bpp, backlight
 * LED PWM 200Hz): ver docs/VBT-ANALYSIS.md e docs/i915_vbt.decoded.txt.
 * A descoberta roda no boot; qualquer falha degrada para o modo GOP
 * silenciosamente (nada e tocado no pipeline/power sequencing nesta fase). */
static struct {
    int valid;
    uint16_t panel_type;
    uint16_t x_res, y_res;
    uint32_t lvds_val, pp_on, pp_off, pp_div, pfit;
    uint32_t dtd_clock_10khz;
    uint32_t dtd_htotal, dtd_vtotal;
    uint16_t dtd_hact, dtd_hblank, dtd_vact, dtd_vblank;
    uint16_t dtd_hsync_start, dtd_hsync_end, dtd_vsync_start, dtd_vsync_end;
    uint8_t bl_type, bl_active_low, bl_min, bl_level;
    uint16_t bl_pwm_freq;
    uint32_t edp_t1_t3, edp_t8, edp_t9, edp_t10, edp_t11_t12;
    uint32_t edp_color_depth;
    uint16_t edp_s3d, edp_t3_opt;
    uint8_t fast_link_rate, fast_link_lanes;
} haswell_vbt;

static uint16_t vbt_rd16(const uint8_t* p) { return (uint16_t)(p[0] | ((uint16_t)p[1] << 8)); }
static uint32_t vbt_rd32(const uint8_t* p) { return (uint32_t)p[0] | ((uint32_t)p[1] << 8) | ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24); }
static int vbt_memcmp(const void* a, const void* b, uint32_t n) {
    const uint8_t* x = (const uint8_t*)a, *y = (const uint8_t*)b;
    for (uint32_t i = 0; i < n; i++) { if (x[i] != y[i]) return (int)x[i] - (int)y[i]; }
    return 0;
}

/* anda pela BDB: blocos = {u8 id, u16 size, u8 data[size]} concatenados apos o header */
static const uint8_t* vbt_find_block(const uint8_t* bdb, uint32_t bdb_hsz, uint32_t bdb_size, uint8_t id) {
    uint32_t pos = bdb_hsz, end = bdb_size;
    while (pos + 3 <= end) {
        uint8_t bid = bdb[pos];
        uint16_t bsz = vbt_rd16(bdb + pos + 1);
        if (pos + 3 + bsz > end) return 0;          /* bloco corrompido */
        if (bid == id) return bdb + pos + 3;
        pos += 3 + bsz;
    }
    return 0;
}

static void vbt_parse_dtd(const uint8_t* dtd, uint32_t *clock, uint32_t *htotal, uint32_t *vtotal,
                          uint16_t *hact_o, uint16_t *hblank_o, uint16_t *vact_o, uint16_t *vblank_o,
                          uint16_t *hs, uint16_t *he, uint16_t *vs, uint16_t *ve) {
    /* estrututra bdb_edid_dtd (18 bytes): clock em 10kHz, limites packados */
    uint16_t clk = vbt_rd16(dtd);
    uint8_t hact_lo = dtd[2], hblank_lo = dtd[3];
    uint8_t hlim = dtd[4], vact_lo = dtd[5], vblank_lo = dtd[6], vlim = dtd[7];
    uint8_t hso_lo = dtd[8], hspw_lo = dtd[9], vsync_pack = dtd[10], flags = dtd[11];
    uint16_t hact = ((uint16_t)(hlim & 0xF0) << 4) | hact_lo;         /* hactive_hi:4 | hactive_lo */
    uint16_t hblank = ((uint16_t)(hlim & 0x0F) << 8) | hblank_lo;
    uint16_t vact = ((uint16_t)(vlim & 0xF0) << 4) | vact_lo;
    uint16_t vblank = ((uint16_t)(vlim & 0x0F) << 8) | vblank_lo;
    uint16_t hsync_off = ((uint16_t)(flags & 0xC0) << 2) | hso_lo;    /* hsync_off_hi:2 | lo */
    uint16_t hsync_pw  = ((uint16_t)(flags & 0x30) << 4) | hspw_lo;
    uint16_t vsync_off = ((uint16_t)(flags & 0x0C) << 2) | ((uint16_t)(vsync_pack & 0xF0) >> 4);
    uint16_t vsync_pw  = ((uint16_t)(flags & 0x03) << 4) | (vsync_pack & 0x0F);
    if (clock)  *clock  = clk;
    if (htotal) *htotal = (uint32_t)hact + hblank;
    if (vtotal) *vtotal = (uint32_t)vact + vblank;
    if (hact_o)   *hact_o   = hact;
    if (hblank_o) *hblank_o = hblank;
    if (vact_o)   *vact_o   = vact;
    if (vblank_o) *vblank_o = vblank;
    if (hs)     *hs     = (uint16_t)(hact + hsync_off);
    if (he)     *he     = (uint16_t)(hact + hsync_off + hsync_pw);
    if (vs)     *vs     = (uint16_t)(vact + vsync_off);
    if (ve)     *ve     = (uint16_t)(vact + vsync_off + vsync_pw);
}

static int vbt_parse_bytes(const uint8_t* vbt, uint32_t vbt_size) {
    if (vbt_size < 64 || vbt_memcmp(vbt, "$VBT", 4) != 0) return -1;
    uint32_t bdb_off = vbt_rd32(vbt + 0x1c);
    if (bdb_off + 22 > vbt_size) return -2;
    const uint8_t* bdb = vbt + bdb_off;
    if (vbt_memcmp(bdb, "BIOS_DATA_BLOCK ", 16) != 0) return -3;
    uint16_t bdb_ver = vbt_rd16(bdb + 16);
    uint16_t bdb_hsz = vbt_rd16(bdb + 18);
    uint16_t bdb_size = vbt_rd16(bdb + 20);
    (void)bdb_ver;
    if (bdb_hsz > bdb_size || bdb_size > vbt_size - bdb_off) return -4;
    const uint8_t* b40 = vbt_find_block(bdb, bdb_hsz, bdb_size, 40);
    const uint8_t* b41 = vbt_find_block(bdb, bdb_hsz, bdb_size, 41);
    const uint8_t* b42 = vbt_find_block(bdb, bdb_hsz, bdb_size, 42);
    const uint8_t* b43 = vbt_find_block(bdb, bdb_hsz, bdb_size, 43);
    const uint8_t* b27 = vbt_find_block(bdb, bdb_hsz, bdb_size, 27);
    const uint8_t* b12 = vbt_find_block(bdb, bdb_hsz, bdb_size, 12);
    const uint8_t* b9  = vbt_find_block(bdb, bdb_hsz, bdb_size, 9);
    char bline[160];
    mod_snprintf(bline, sizeof(bline), "video: BDB version=%d (blocks 40=%p 41=%p 42=%p 43=%p 27=%p 12=%p 9=%p)\n",
                 bdb_ver, (void*)b40, (void*)b41, (void*)b42, (void*)b43, (void*)b27, (void*)b12, (void*)b9);
    serial_puts(bline);
    /* panel type: BDB <= 211 -> byte 0 (212+: byte 1) */
    uint16_t panel = 0;
    uint32_t dps = 0, blt = 0;
    if (b40) {
        panel = (bdb_ver >= 212) ? b40[1] : b40[0];
        blt = vbt_rd32(b40 + 20);   /* LED backlight bits por painel (1 bit/painel) */
        dps = vbt_rd32(b40 + 16);   /* DRRS: bit set = dynamic, limpar = estatic */
        mod_snprintf(bline, sizeof(bline), "video: LFP options: panel_type=%d pfit_bits=0x%02x channel=0x%08x dps_bits=0x%08x blt_bits=0x%08x\n",
                     panel, b40[2], vbt_rd32(b40 + 4), dps, blt);
        serial_puts(bline);
    }
    /* pointer table: byte 0 = flags/num (observado: 3); depois triples {u16 off-from-BDB, u8 size}.
     * A partir do byte 1: 16 paineis x 3 triples (fp/dvo/pnp) + triple do nome. */
    if (b41 && panel < 16) {
        uint32_t fp_off = 0, dvo_off = 0;
        uint32_t p = 1 + (uint32_t)panel * 9;      /* 3 triples de 3 bytes */
        fp_off  = vbt_rd16(b41 + p);
        p += 3;
        dvo_off = vbt_rd16(b41 + p);
        mod_snprintf(bline, sizeof(bline), "video: LFP ptrs (painel %d): fp_timing@bdb+0x%x dvo@bdb+0x%x\n",
                     panel, fp_off, dvo_off);
        serial_puts(bline);
        if (b42 && fp_off && (bdb_off + fp_off + 8) <= vbt_size) {
            const uint8_t* fp = bdb + fp_off;
            haswell_vbt.x_res = vbt_rd16(fp);
            haswell_vbt.y_res = vbt_rd16(fp + 2);
            /* fp timing: x,y depois pares {reg,val} */
            uint32_t fplen = vbt_rd16(bdb + fp_off + 1) + 3;   /* nao confiavel; ler ate o fim do bloco */
            (void)fplen;
            /* pares reg/val por iteracao */
            const uint8_t* t = fp + 4;
            int npair = 0;
            uint32_t third_reg = 0;
            while (t + 8 <= bdb + bdb_size && npair < 6) {
                uint32_t reg = vbt_rd32(t), val = vbt_rd32(t + 4);
                mod_snprintf(bline, sizeof(bline), "video: fp reg[%d] 0x%06x = 0x%08x\n", npair, reg, val);
                serial_puts(bline);
                if (reg == 0x000E1180) haswell_vbt.lvds_val = val;
                else if (reg == 0x000C7208) haswell_vbt.pp_on = val;
                else if (reg == 0x000C720C) haswell_vbt.pp_off = val;
                else if (reg == 0x000C7210) haswell_vbt.pp_div = val;
                else if (reg == 0x00061210) haswell_vbt.pfit = val;
                else if (npair == 3) third_reg = val;
                t += 8; npair++;
            }
            (void)third_reg;
            mod_snprintf(bline, sizeof(bline), "video: painel nativo %dx%d (fp timing %u dwords)\n",
                         haswell_vbt.x_res, haswell_vbt.y_res, npair);
            serial_puts(bline);
        }
        if (b42 && dvo_off && (bdb_off + dvo_off + 18) <= vbt_size) {
            const uint8_t* dtd = bdb + dvo_off;
            uint32_t clk; uint32_t ht, vt; uint16_t ha, hb, va, vb, hs, he, vs, ve;
            vbt_parse_dtd(dtd, &clk, &ht, &vt, &ha, &hb, &va, &vb, &hs, &he, &vs, &ve);
            haswell_vbt.dtd_clock_10khz = clk;
            haswell_vbt.dtd_htotal = ht; haswell_vbt.dtd_vtotal = vt;
            haswell_vbt.dtd_hact = ha; haswell_vbt.dtd_hblank = hb;
            haswell_vbt.dtd_vact = va; haswell_vbt.dtd_vblank = vb;
            haswell_vbt.dtd_hsync_start = hs; haswell_vbt.dtd_hsync_end = he;
            haswell_vbt.dtd_vsync_start = vs; haswell_vbt.dtd_vsync_end = ve;
            mod_snprintf(bline, sizeof(bline), "video: DTD: %dx%d clk=%u kHz htotal=%u vtotal=%u hsync=[%u,%u] vsync=[%u,%u]\n",
                         ha, va, clk * 10u, ht, vt, hs, he, vs, ve);
            serial_puts(bline);
        }
    }
    /* backlight: entry_size na posicao 0; entradas de 6 bytes; depois levels[16] */
    if (b43) {
        uint8_t esz = b43[0];
        if (esz >= 6 && esz <= 16) {
            const uint8_t* e = b43 + 1 + (uint32_t)panel * esz;
            haswell_vbt.bl_type = e[0] & 0x3u;
            haswell_vbt.bl_active_low = (e[0] >> 2) & 0x1u;
            haswell_vbt.bl_pwm_freq = vbt_rd16(e + 1);
            haswell_vbt.bl_min = e[3];
            const uint8_t* lvl = b43 + 1 + 16u * esz;
            haswell_vbt.bl_level = lvl[panel];
            mod_snprintf(bline, sizeof(bline), "video: backlight: type=%u(%s) freq=%uHz min=%u level=%u active_low=%u\n",
                         haswell_vbt.bl_type, haswell_vbt.bl_type == 2 ? "PWM" : "outros",
                         haswell_vbt.bl_pwm_freq, haswell_vbt.bl_min, haswell_vbt.bl_level, haswell_vbt.bl_active_low);
            serial_puts(bline);
        }
    }
    /* eDP: power sequences (16 x 10 bytes), depois color_depth, fast_link_params, msa, s3d, t3_opt */
    if (b27) {
        const uint8_t* ps = b27;
        haswell_vbt.edp_t1_t3 = vbt_rd16(ps + 0);
        haswell_vbt.edp_t8    = vbt_rd16(ps + 2);
        haswell_vbt.edp_t9    = vbt_rd16(ps + 4);
        haswell_vbt.edp_t10   = vbt_rd16(ps + 6);
        haswell_vbt.edp_t11_t12 = vbt_rd16(ps + 8);
        haswell_vbt.edp_color_depth = vbt_rd32(ps + 160);
        const uint8_t* fl = ps + 164 + (uint32_t)panel * 2;
        haswell_vbt.fast_link_rate  = fl[0] & 0x0Fu;
        haswell_vbt.fast_link_lanes = fl[0] >> 4;
        haswell_vbt.edp_t3_opt = vbt_rd16(ps + 202);
        mod_snprintf(bline, sizeof(bline), "video: eDP: T1+T3=%u T8=%u T9=%u T10=%u T11+T12=%u color_depth=%u(0=18bpp) fast_link=rate%u lanes%u t3_opt=%u\n",
                     haswell_vbt.edp_t1_t3, haswell_vbt.edp_t8, haswell_vbt.edp_t9, haswell_vbt.edp_t10,
                     haswell_vbt.edp_t11_t12, haswell_vbt.edp_color_depth,
                     haswell_vbt.fast_link_rate, haswell_vbt.fast_link_lanes, haswell_vbt.edp_t3_opt);
        serial_puts(bline);
    }
    if (b12) {
        /* DRRS = bit 5 de "Driver Feature Flags" (u16 em offset 12): so reporta os bits crus */
        uint16_t feat = vbt_rd16(b12 + 12);
        mod_snprintf(bline, sizeof(bline), "video: driver features=0x%04x (ps/drrs/psr bits dependem da versao)\n", feat);
        serial_puts(bline);
    }
    if (b9) {
        mod_snprintf(bline, sizeof(bline), "video: PSR table presente (entry do painel %u: %02x %02x %02x %02x %02x %02x)\n",
                     panel, b9[panel * 6], b9[panel * 6 + 1], b9[panel * 6 + 2], b9[panel * 6 + 3], b9[panel * 6 + 4], b9[panel * 6 + 5]);
        serial_puts(bline);
    }
    haswell_vbt.panel_type = panel;
    haswell_vbt.valid = 1;
    /* Fase 2a (somente leitura): dump dos registradores de backlight do PCH.
     * Nenhum byte e escrito nesta etapa — so logs. Acesso alinhado a dword. */
    if (mmio) {
        volatile uint32_t* r = (volatile uint32_t*)((volatile uint8_t*)mmio);
        uint32_t ctl1 = r[0xC8250u / 4u];
        uint32_t ctl2 = r[0xC8254u / 4u];
        uint32_t rclk_raw = r[0xC6204u / 4u];
        /* LPT-LP (Haswell-ULT): periodo em bits[31:16], duty em bits[15:0].
         * Verificado contra o VBT (200 Hz) com rawclk=24 MHz:
         * 24e6 / (128 * 937) = 200.07 Hz — bate exato. */
        uint32_t period = (ctl2 >> 16) & 0xFFFFu;
        uint32_t duty = ctl2 & 0xFFFFu;
        uint32_t rawclk = rclk_raw & 0x3FFu;      /* frequencia PCH em MHz */
        uint32_t pct = (period == 0) ? 0 : (duty * 100u / period);
        uint32_t hz = (period == 0) ? 0 : (rawclk * 1000000u / (128u * period));
        mod_snprintf(bline, sizeof(bline),
            "video: backlight PCH: CTL1=0x%08x (enable=%u override=%u polarity=%u) CTL2=0x%08x (period=%u duty=%u) rawclk=%uMHz pwm=%uHz brilho=%u%%\n",
            ctl1, (ctl1 >> 31u) & 1u, (ctl1 >> 30u) & 1u, (ctl1 >> 29u) & 1u,
            ctl2, period, duty, rawclk, hz, pct);
        serial_puts(bline);
#ifndef BLC_BLINK_TEST
#define BLC_BLINK_TEST 1
#endif
        /* Fase 2b: blink do backlight no boot — apaga ~1s e liga de novo
         * mexendo so no bit BLM_PCH_PWM_ENABLE (CTL1 bit 31). O painel nunca
         * e desligado; se algo travar, proximo power-cycle restaura.
         * Fase 2c: tambem testa o duty cycle (brilho) — vai a 50% por ~1s e
         * volta ao original (100%). Recupera com o proximo reboot. */
        if (BLC_BLINK_TEST) {
            uint64_t t0 = api->pit_ticks();
            r[0xC8250u / 4u] = ctl1 & ~0x80000000u;      /* backlight OFF */
            for (;;) {
                uint64_t t = api->pit_ticks();
                if (t - t0 >= 6ULL) break;               /* ~100ms @ 60 Hz */
                __asm__ volatile("pause");
            }
            r[0xC8250u / 4u] = ctl1;                     /* backlight ON */
            uint32_t back = r[0xC8250u / 4u];
            /* Fase 2c: brilho -> 50% -> volta */
            uint32_t half = ((ctl2 >> 16) & 0xFFFFu) / 2u;
            uint32_t ctl2_half = (ctl2 & 0xFFFF0000u) | half;
            r[0xC8254u / 4u] = ctl2_half;                /* duty = 50% do periodo */
            t0 = api->pit_ticks();
            for (;;) {
                uint64_t t = api->pit_ticks();
                if (t - t0 >= 6ULL) break;               /* ~100ms @ 60 Hz */
                __asm__ volatile("pause");
            }
            r[0xC8254u / 4u] = ctl2;                     /* duty original */
            uint32_t back2 = r[0xC8254u / 4u];
            mod_snprintf(bline, sizeof(bline), "video: teste backlight: off/1s/on ctl1 before=0x%08x after=0x%08x | brilho 50%%/1s ctl2 before=0x%08x after=0x%08x\n",
                         ctl1, back, ctl2, back2);
            serial_puts(bline);
        }
    }
    return 0;
}

/* copia a VBT da option ROM; retorna kmalloc'd buffer ou NULL */
static uint8_t* vbt_rom_copy(uint64_t rom_phys, uint32_t *out_size) {
    /* a ROM comeca com 0x55AA; o cabecalho PCI Data Structure esta num offset
     * apontado pelos bytes 0x18..0x1b; a imagem pode conter varios ROMs,
     * procuramos "$VBT" em toda a ROM varrida em 512B units. */
    volatile uint8_t *rom = (volatile uint8_t *)(uintptr_t)rom_phys;
    if (rom[0] != 0x55 || rom[1] != 0xAA) { serial_puts("video: option ROM sem assinatura 0x55AA\n"); return 0; }
    /* PCI Data Structure offset (u32 alinhado a 512) */
    uint32_t pcdr = vbt_rd32((const uint8_t *)(rom + 0x18)) & ~0x1FFu;
    if (pcdr >= 0x100000u) { serial_puts("video: PCI Data Structure fora da ROM\n"); return 0; }
    /* percorre todas as imagens da option ROM (VGA BIOS -> Video BIOS Table) */
    uint32_t off = 0;
    for (int image = 0; image < 8 && off + 512 <= 0x100000u; image++) {
        if (rom[off] != 0x55 || rom[off + 1] != 0xAA) break;
        /* tamanho desta imagem em unidades de 512 bytes */
        uint16_t img_code_len = rom[off + 2];
        uint32_t img_len;
        if (img_code_len == 0) img_len = 512;
        else img_len = (uint32_t)img_code_len * 512u;
        if (img_len > 0x100000u || img_len == 0) break;
        /* varre a imagem atras do "$VBT" */
        for (uint32_t i = off; i + 512 <= off + img_len; i += 512) {
            for (uint32_t j = i; j + 4 <= i + 512; j++) {
                if (rom[j] == '$' && rom[j + 1] == 'V' && rom[j + 2] == 'B' && rom[j + 3] == 'T') {
                    uint32_t vbt_size = vbt_rd16((const uint8_t *)(rom + j + 0x18));
                    if (vbt_size == 0 || vbt_size > 0x8000u) vbt_size = 0x2000u;  /* sanidade: cap 32KB */
                    if (j + vbt_size > off + img_len) vbt_size = off + img_len - j;
                    uint8_t* buf = (uint8_t*)api->kmalloc(vbt_size);
                    if (!buf) return 0;
                    api->memcpy(buf, (const void*)(rom + j), vbt_size);
                    *out_size = vbt_size;
                    return buf;
                }
            }
        }
        off += img_len;
    }
    serial_puts("video: $VBT nao encontrada na option ROM\n");
    return 0;
}

/* varredura read-only de memoria baixa atras de "$VBT" (VGA shadow /
 * ACPI OpRegion vivem ali neste hardware — nao ha option ROM no IGD).
 * Retorna copia kmalloc'd ou NULL. */
static uint8_t* vbt_scan_lowmem(uint32_t start, uint32_t end, uint32_t *out_size) {
    volatile uint8_t *p = (volatile uint8_t *)(uintptr_t)start;
    uint32_t range = end - start;
    for (uint32_t off = 0; off + 0x30 <= range; off++) {
        if (p[off] != '$' || p[off + 1] != 'V' || p[off + 2] != 'B' || p[off + 3] != 'T') continue;
        uint16_t vsz = vbt_rd16((const uint8_t *)(p + off + 0x18));
        if (vsz < 64 || vsz > 0x8000u) continue;   /* sanidade */
        if (off + vsz > range) vsz = (uint16_t)(range - off);
        uint8_t* buf = (uint8_t*)api->kmalloc(vsz);
        if (!buf) return 0;
        api->memcpy(buf, (const void*)(p + off), vsz);
        *out_size = vsz;
        return buf;
    }
    return 0;
}

static void vbt_iniciar(void) {
    if (gpu_bus < 0) return;
    uint8_t bus = (uint8_t)gpu_bus, dev = (uint8_t)gpu_dev, func = (uint8_t)gpu_func;
    uint32_t saved = api->pci_config_read(bus, dev, func, 0x30);
    /* habilita decode do ROM (bit 0); guarda o valor original p/ restaurar */
    api->pci_config_write(bus, dev, func, 0x30, saved | 0x1u);
    uint32_t phys_lo = api->pci_config_read(bus, dev, func, 0x30);
    uint32_t rom_size = 0;
    uint8_t* vbt = 0;
    if ((phys_lo == 0xFFFFFFFFu) || ((phys_lo & ~0x7FFu) == 0)) {
        serial_puts("video: option ROM inutilizavel (BAR invalido); varrendo memoria baixa\n");
        api->pci_config_write(bus, dev, func, 0x30, saved);
        /* este Haswell nao publica a VBIOS/OpRegion no PCI ROM BAR; a VBT
         * vive na memoria baixa (VGA shadow / ACPI OpRegion) */
        vbt = vbt_scan_lowmem(0xC0000, 0x100000, &rom_size);
        if (vbt) serial_puts("video: VBT encontrada na shadow (0xC0000-0xFFFFF)\n");
        if (!vbt) {
            vbt = vbt_scan_lowmem(0x100000, 0x500000, &rom_size);
            if (vbt) serial_puts("video: VBT encontrada na memoria baixa (0x100000-0x500000)\n");
        }
    } else {
        uint64_t rom_phys = phys_lo & ~0x7FFull;
        vbt = vbt_rom_copy(rom_phys, &rom_size);
        api->pci_config_write(bus, dev, func, 0x30, saved);   /* desabilita o ROM de novo */
        if (vbt) {
            char rline[96];
            mod_snprintf(rline, sizeof(rline), "video: VBT encontrada na option ROM (phys=0x%llx, %u bytes)\n",
                         (unsigned long long)rom_phys, rom_size);
            serial_puts(rline);
        }
    }
    if (!vbt) { serial_puts("video: VBT nao encontrada; modo GOP mantido\n"); return; }
    char bline[96];
    if (vbt_parse_bytes(vbt, rom_size) == 0) {
        mod_snprintf(bline, sizeof(bline), "video: VBT OK: painel=%d nativo=%dx%d (GOP mantido por enquanto)\n",
                     haswell_vbt.panel_type, haswell_vbt.x_res, haswell_vbt.y_res);
        serial_puts(bline);
    } else {
        serial_puts("video: VBT invalida; modo GOP mantido\n");
    }
    api->kfree(vbt);
}

/* BLT_SELFTEST=1: executa igpu_iniciar_full() no boot (escreve no GPU;
 * se travar o HW, proximo power-cycle recupera; o boot.log registra ate
 * onde chegou). 0 = modo seguro (padrao). */
#ifndef TRIXIE_BLT_SELFTEST
#define TRIXIE_BLT_SELFTEST 0
#endif

static int igpu_iniciar_full(void);
static int igpu_iniciar(void) {
    /* PROBE-ONLY ou SELFTEST: ver TRIXIE_BLT_SELFTEST */
    if (probe_pci() != 0) { serial_puts("intel_hd: nenhuma Intel HD Graphics Haswell achada\n"); return -1; }
    log_pci_config();
    vbt_iniciar();
#if TRIXIE_BLT_SELFTEST
    serial_puts("intel_hd: SELFTEST do BCS ativo (escreve no GPU)\n");
    return igpu_iniciar_full();
#else
    serial_puts("intel_hd: modo seguro; Blitter desativado para estabilizar o boot\n");
#endif
    igpu_api_t tbl = { igpu_fill_rect, igpu_blt_ready, igpu_backlight_set, igpu_backlight_get };
    api->igpu_register(&tbl);
    api->igpu_report_blt(0);
    return 0;
}

/* LPT-LP (Haswell-ULT): BLC_PWM_PCH_CTL2 (0xC8254) — period bits[31:16],
 * duty bits[15:0]. Brilho 0..100 -> duty = period*pct/100. */
static int igpu_backlight_set(int percent) {
    if (!igpu_found || !mmio) return -1;
    if (percent < 0) percent = 0;
    if (percent > 100) percent = 100;
    volatile uint32_t* r = (volatile uint32_t*)((volatile uint8_t*)mmio);
    uint32_t ctl2 = r[0xC8254u / 4u];
    uint32_t period = (ctl2 >> 16) & 0xFFFFu;
    if (period == 0) return -1;
    uint32_t duty = (uint32_t)(((uint64_t)period * (uint32_t)percent) / 100u);
    if (duty > period) duty = period;
    r[0xC8254u / 4u] = (ctl2 & 0xFFFF0000u) | (duty & 0xFFFFu);
    return 0;
}
static int igpu_backlight_get(void) {
    if (!igpu_found || !mmio) return -1;
    volatile uint32_t* r = (volatile uint32_t*)((volatile uint8_t*)mmio);
    uint32_t ctl2 = r[0xC8254u / 4u];
    uint32_t period = (ctl2 >> 16) & 0xFFFFu;
    uint32_t duty = ctl2 & 0xFFFFu;
    if (period == 0) return -1;
    return (int)((duty * 100u) / period);
}
static int igpu_fill_rect(int x, int y, int w, int h, uint32_t cor, uint64_t dst_phys, uint32_t pitch) {
    if (!igpu_blt_ready()) return -1;
    return blt_fill(dst_phys, pitch, x, y, w, h, cor);
}

/* ====== entry point do modulo ====== */
/* dump do bootlog para o disco (chamado a cada etapa: forense de trava) */
static void igpu_save_log(void) {
    if (api && api->bootlog_save) api->bootlog_save("/dados/boot.log");
}
static void igpu_shout(const char *s) {
    if (api && api->con_puts) api->con_puts(s);
}

int module_entry(const kernel_api_t* a) {
    api = a;
    igpu_save_log();
    igpu_iniciar();        /* Fase Intel: MODO SEGURO (sem escrita no GPU) */
    igpu_save_log();
    igpu_api_t tbl = { igpu_fill_rect, igpu_blt_ready, igpu_backlight_set, igpu_backlight_get };
    api->igpu_register(&tbl);
    api->igpu_report_blt(igpu_blt_ready());
    return 0;
}
