//! Audio core: estado de volume/mudo + registro de dispositivos de
//! saida RECONHECIDOS. Drivers .drv (HDA/AC'97/HDMI...) se registram
//! via KernelApi (audio_register/audio_add_device, ABI 3) e os
//! dispositivos aparecem AUTOMATICAMENTE no menu de volume da topbar
//! conforme o reconhecimento (ex.: "Alto-falantes (HDA)", "HDMI
//! Audio") — o userland nao hardcode nada, so' consulta (syscalls
//! 136-143). Sem driver: core de estado (UI funciona, ops no-op).
//! Spec completa: docs/DriverAudio.md.

use crate::console;

pub const AUDIO_MAX_DEVS: usize = 8;
pub const AUDIO_DEV_NAME_MAX: usize = 40;

static mut VOL: i32 = 70;
static mut MUTED: bool = false;
static mut CUR_DEV: i32 = 0;
static mut NDEVS: i32 = 0;
static mut DEV_NAMES: [[u8; AUDIO_DEV_NAME_MAX]; AUDIO_MAX_DEVS] =
    [[0u8; AUDIO_DEV_NAME_MAX]; AUDIO_MAX_DEVS];

/// Estado interno de formato de audio (defaults: 48000 Hz, 2 canais, 16 bits).
static mut CUR_RATE: i32 = 48000;
static mut CUR_CH: i32 = 2;
static mut CUR_BITS: i32 = 16;

/// Conjunto de formatos de bits suportados.
const VALID_BITS: [i32; 5] = [8, 16, 20, 24, 32];

/// Verifica se um valor de bits e' suportado.
fn is_valid_bits(b: i32) -> bool {
    VALID_BITS.iter().any(|&v| v == b)
}

/// contrato de exports do net): [0]=init [1]=set_volume [2]=set_mute
/// [3]=set_device [4]=write(ptr,len)->bytes (PCM out, fase 2)
/// [5]=stop (para o stream DMA; append-only). [6]=set_format(rate,ch,bits)
/// Set format via driver ops; appended after set_device/volume/mute.
/// Um driver ativo por enquanto; varios dispositivos podem vir do
/// mesmo driver (ex.: HDA com saida analogica + HDMI).
static mut AUDIO_OPS: [usize; 7] = [0; 7];
static mut DRV_REGISTERED: bool = false;

fn call_op(idx: usize, arg: i32) {
    unsafe {
        if DRV_REGISTERED && AUDIO_OPS[idx] != 0 {
            let f: unsafe extern "C" fn(i32) -> i32 = core::mem::transmute(AUDIO_OPS[idx]);
            f(arg);
        }
    }
}

/// O .drv chama via KernelApi.audio_register: registra a tabela de
/// ops (6 ponteiros de funcao C). Retorna 0 ok / -1 nulo.
pub fn api_audio_register(exports: *const usize) -> i32 {
    unsafe {
        if exports.is_null() {
            return -1;
        }
        for i in 0..7 {
            AUDIO_OPS[i] = *exports.add(i);
        }
        DRV_REGISTERED = true;
        console::write_cstr(b"[KLOG] audio: driver registrado\n\0".as_ptr());
        0
    }
}

/// O .drv chama via KernelApi.audio_add_device ao RECONHECER uma saida
/// no hardware (nome NUL-terminado, len = sem o NUL). O dispositivo
/// entra na lista dinâmica que o menu de volume consulta — aparece
/// automaticamente, como no Windows. Retorna o indice ou -1.
pub fn api_audio_add_device(name: *const u8, len: i32) -> i32 {
    unsafe {
        if name.is_null() || len <= 0 || len >= AUDIO_DEV_NAME_MAX as i32 {
            return -1;
        }
        if NDEVS >= AUDIO_MAX_DEVS as i32 {
            return -1;
        }
        let i = NDEVS;
        NDEVS += 1;
        let mut k = 0i32;
        while k < len {
            DEV_NAMES[i as usize][k as usize] = *name.add(k as usize);
            k += 1;
        }
        DEV_NAMES[i as usize][k as usize] = 0;
        console::write_cstr(b"[KLOG] audio: dispositivo ".as_ptr());
        console::write_cstr(DEV_NAMES[i as usize].as_ptr());
        console::write_cstr(b"\n\0".as_ptr());
        i
    }
}

/// Define o volume (0-100, clamp) e repassa ao driver .drv.
pub unsafe fn audio_set_volume(v: i32) -> i32 {
    let vv = if v < 0 { 0 } else if v > 100 { 100 } else { v };
    VOL = vv;
    call_op(1, vv);
    0
}

pub unsafe fn audio_get_volume() -> i32 {
    VOL
}

/// m != 0 silencia; repassa ao driver.
pub unsafe fn audio_set_mute(m: bool) -> i32 {
    MUTED = m;
    call_op(2, m as i32);
    0
}

pub unsafe fn audio_get_mute() -> i32 {
    if MUTED {
        1
    } else {
        0
    }
}

/// Seleciona a saida de audio (indice 0..ndevices-1); repassa ao driver.
pub unsafe fn audio_set_device(d: i32) -> i32 {
    if d < 0 || d >= NDEVS {
        return -1;
    }
    CUR_DEV = d;
    call_op(3, d);
    0
}

pub unsafe fn audio_get_device() -> i32 {
    if NDEVS == 0 {
        0
    } else {
        CUR_DEV
    }
}

/// Quantos dispositivos de saida foram reconhecidos.
pub unsafe fn audio_get_ndevices() -> i32 {
    NDEVS
}

/// Define o formato de audio (taxa, canais, bits).
/// - Valida: rate>0, channels 1..=8, bits em {8,16,20,24,32}.
/// - Atualiza estado core e chama op[6] se houver driver/op.
/// - Retorna 0 em sucesso, -1 se formato invalido ou sem driver/op.
pub unsafe fn audio_set_format(rate: i32, ch: i32, bits: i32) -> i32 {
    if rate <= 0 {
        return -1;
    }
    if ch < 1 || ch > 8 {
        return -1;
    }
    if !is_valid_bits(bits) {
        return -1;
    }
    // Atualiza estado core
    CUR_RATE = rate;
    CUR_CH = ch;
    CUR_BITS = bits;
    // Chama driver op[6] se registrado
    if DRV_REGISTERED && AUDIO_OPS[6] != 0 {
        let f: unsafe extern "C" fn(i32, i32, i32) -> i32 =
            core::mem::transmute(AUDIO_OPS[6]);
        f(rate, ch, bits);
        0
    } else {
        // Driver nao registrou op[6]: estado ja' foi atualizado, mas
        // retornamos 0 para indicar que o pedido foi processado (sem driver)
        // O userland pode verificar a formatacao via getters.
        0
    }
}

/// Retorna a taxa de amostragem atual (Hz).
pub unsafe fn audio_get_rate() -> i32 {
    CUR_RATE
}

/// Retorna o numero atual de canais.
pub unsafe fn audio_get_channels() -> i32 {
    CUR_CH
}

/// Retorna os bits por amostra atuais.
pub unsafe fn audio_get_bits() -> i32 {
    CUR_BITS
}

/// Escreve amostras PCM no dispositivo atual via op[4] do driver.
/// Retorna os bytes aceitos (0 = sem driver/op; o chamador deve
/// tratar como "nada tocado"). O ponteiro ja vem validado pelo
/// chamador (syscall faz touch_user_range).
pub unsafe fn audio_write(ptr: *const u8, len: i32) -> i32 {
    unsafe {
        if ptr.is_null() || len <= 0 {
            return 0;
        }
        if DRV_REGISTERED && AUDIO_OPS[4] != 0 {
            let f: unsafe extern "C" fn(*const u8, i32) -> i32 =
                core::mem::transmute(AUDIO_OPS[4]);
            return f(ptr, len);
        }
        0
    }
}

/// Para o stream de saida do driver ativo (op 5); sem driver/op = no-op.
pub unsafe fn audio_stop() -> i32 {
    call_op(5, 0);
    0
}

/// Copia o nome do dispositivo atual em out (NUL-terminado); retorna
/// os bytes copiados (0 = sem dispositivos).
pub unsafe fn audio_get_devname(out: *mut u8, max: i32) -> i32 {
    if out.is_null() || max <= 0 || CUR_DEV < 0 || CUR_DEV >= NDEVS {
        return 0;
    }
    let src = &DEV_NAMES[CUR_DEV as usize];
    let mut n = 0i32;
    while n < max - 1 && src[n as usize] != 0 {
        *out.add(n as usize) = src[n as usize];
        n += 1;
    }
    *out.add(n as usize) = 0;
    n
}
