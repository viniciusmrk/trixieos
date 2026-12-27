//! Parser MP4 (ISO BMFF) mínimo para o Player do TrixieOS.
//! Detecta faixas de áudio/vídeo e extrai metadados básicos (codec, timescale, duração).
//! Não é decodificador: AAC/H.264 ainda precisam de decoder separado.

fn rd_u32(buf: &[u8], off: usize) -> u32 {
    // ISO BMFF e big-endian
    ((buf[off] as u32) << 24) | ((buf[off + 1] as u32) << 16)
        | ((buf[off + 2] as u32) << 8) | (buf[off + 3] as u32)
}

fn rd_u16(buf: &[u8], off: usize) -> u16 {
    ((buf[off] as u16) << 8) | (buf[off + 1] as u16)
}

fn rd_u8(buf: &[u8], off: usize) -> u8 {
    buf[off]
}

/// Lê o cabeçalho de uma box ISO BMFF.
/// Retorna Some((tamanho_total_da_box, tamanho_do_cabecalho)) ou None se o
/// cabeçalho for inválido/truncado (aí o parse deve parar com false).
///
/// - size == 0: a box se estende até o fim do container pai (`end`).
///   Exige pelo menos 8 bytes restantes, senão é inválido.
/// - size == 1: largesize de 64 bits logo após o fourcc (cabeçalho de 16
///   bytes). O largesize deve ser >= 16 e caber no container.
/// - size >= 8: cabeçalho normal de 8 bytes; o tamanho deve caber no container.
///
/// Como todo retorno válido tem tamanho >= 8 (na prática >= 16 no caso 64-bit),
/// qualquer loop que use este helper sempre avança: não há loop infinito.
fn read_box_header(buf: &[u8], off: usize, end: usize) -> Option<(usize, usize)> {
    if off + 8 > end {
        return None;
    }
    let remaining = end - off; // off + 8 <= end => sem overflow
    let size32 = rd_u32(buf, off) as u64;
    match size32 {
        0 => {
            // Box "extends to end of container": válida se sobram >= 8 bytes.
            if remaining < 8 {
                None
            } else {
                Some((remaining, 8))
            }
        }
        1 => {
            // 64-bit largesize: precisa de 16 bytes de cabeçalho.
            if remaining < 16 {
                return None;
            }
            let mut largesize: u64 = 0;
            for i in 0..8 {
                largesize = (largesize << 8) | buf[off + 8 + i] as u64;
            }
            if largesize < 16 || largesize > remaining as u64 {
                return None;
            }
            Some((largesize as usize, 16))
        }
        _ => {
            if size32 < 8 || size32 > remaining as u64 {
                return None;
            }
            Some((size32 as usize, 8))
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Mp4Track {
    pub track_id: u32,
    pub handler: [u8; 4], // 'soun' ou 'vide'
    pub codec: [u8; 4],   // 'mp4a', 'avc1', etc.
    pub timescale: u32,
    pub duration: u32,
    pub sample_count: u32,
    pub has_audio: bool,
    pub has_video: bool,
}

pub struct Mp4File {
    pub tracks: [Mp4Track; 4],
    pub track_n: i32,
}

impl Mp4File {
    pub fn new() -> Self {
        Self {
            tracks: [Mp4Track::default(); 4],
            track_n: 0,
        }
    }

    pub fn parse(&mut self, buf: &[u8], len: usize) -> bool {
        if len < 12 {
            return false;
        }
        // MP4 começa com ftyp box
        if &buf[4..8] != b"ftyp" {
            return false;
        }
        self.track_n = 0;
        self.walk(buf, 8, len, 0)
    }

    fn walk(&mut self, buf: &[u8], off: usize, end: usize, depth: i32) -> bool {
        if depth > 12 {
            return false;
        }
        let mut off = off;
        while off + 8 <= end {
            let (size, hdr_len) = match read_box_header(buf, off, end) {
                Some(h) => h,
                None => return false, // cabeçalho inválido: para o parse
            };
            let typ = [buf[off + 4], buf[off + 5], buf[off + 6], buf[off + 7]];
            let content = off + hdr_len;
            let box_end = off + size; // size >= hdr_len >= 8 => sempre avança
            match &typ {
                b"moov" => {
                    if !self.walk(buf, content, box_end, depth + 1) {
                        return false;
                    }
                }
                b"trak" => {
                    if self.track_n < 4 {
                        if !self.parse_trak(buf, content, box_end) {
                            return false;
                        }
                    }
                }
                _ => {}
            }
            off = box_end;
        }
        true
    }

    fn parse_trak(&mut self, buf: &[u8], off: usize, end: usize) -> bool {
        let mut tr = off;
        while tr + 8 <= end {
            let (size, hdr_len) = match read_box_header(buf, tr, end) {
                Some(h) => h,
                None => return false,
            };
            let typ = [buf[tr + 4], buf[tr + 5], buf[tr + 6], buf[tr + 7]];
            match &typ {
                b"mdia" => {
                    if !self.parse_mdia(buf, tr + hdr_len, tr + size) {
                        return false;
                    }
                }
                _ => {}
            }
            tr += size;
        }
        true
    }

    fn parse_mdia(&mut self, buf: &[u8], off: usize, end: usize) -> bool {
        let mut md = off;
        let mut timescale = 0u32;
        let mut duration = 0u32;
        let mut handler = [0u8; 4];
        let mut codec = [0u8; 4];
        let mut sample_count = 0u32;

        while md + 8 <= end {
            let (size, hdr_len) = match read_box_header(buf, md, end) {
                Some(h) => h,
                None => return false,
            };
            let typ = [buf[md + 4], buf[md + 5], buf[md + 6], buf[md + 7]];
            match &typ {
                b"mdhd" => {
                    // v0: +8 ver/flags, +12 creation, +16 modification,
                    //     +20 timescale, +24 duration (offsets relativos ao
                    //     início da box, válidos para header 8 ou 16 bytes)
                    if md + 28 <= end {
                        timescale = rd_u32(buf, md + 20);
                        duration = rd_u32(buf, md + 24);
                    }
                }
                b"hdlr" => {
                    if md + 16 <= end {
                        handler = [buf[md + 12], buf[md + 13], buf[md + 14], buf[md + 15]];
                    }
                }
                b"minf" => {
                    if !self.parse_minf(buf, md + hdr_len, md + size, &mut codec, &mut sample_count)
                    {
                        return false;
                    }
                }
                _ => {}
            }
            md += size;
        }

        if self.track_n < 4 {
            self.tracks[self.track_n as usize] = Mp4Track {
                track_id: self.track_n as u32 + 1,
                handler,
                codec,
                timescale,
                duration,
                sample_count,
                has_audio: handler == *b"soun",
                has_video: handler == *b"vide",
            };
            self.track_n += 1;
        }
        true
    }

    fn parse_minf(
        &mut self,
        buf: &[u8],
        off: usize,
        end: usize,
        codec: &mut [u8; 4],
        sample_count: &mut u32,
    ) -> bool {
        let mut mn = off;
        while mn + 8 <= end {
            let (size, hdr_len) = match read_box_header(buf, mn, end) {
                Some(h) => h,
                None => return false,
            };
            let typ = [buf[mn + 4], buf[mn + 5], buf[mn + 6], buf[mn + 7]];
            match &typ {
                b"stbl" => {
                    if !self.parse_stbl(buf, mn + hdr_len, mn + size, codec, sample_count) {
                        return false;
                    }
                }
                _ => {}
            }
            mn += size;
        }
        true
    }

    fn parse_stbl(
        &mut self,
        buf: &[u8],
        off: usize,
        end: usize,
        codec: &mut [u8; 4],
        sample_count: &mut u32,
    ) -> bool {
        let mut st = off;
        while st + 8 <= end {
            let (size, _hdr_len) = match read_box_header(buf, st, end) {
                Some(h) => h,
                None => return false,
            };
            let typ = [buf[st + 4], buf[st + 5], buf[st + 6], buf[st + 7]];
            match &typ {
                b"stsd" => {
                    // stsd: box header(8) + version/flags(4) + entry_count(4)
                    // entry: size(4) + fourcc(4) em st+16/st+20
                    if st + 24 <= end {
                        let entry_count = rd_u32(buf, st + 12);
                        if entry_count > 0 {
                            let entry_type = [buf[st + 20], buf[st + 21], buf[st + 22], buf[st + 23]];
                            *codec = entry_type;
                        }
                    }
                }
                b"stts" => {
                    if st + 16 <= end {
                        let entry_count = rd_u32(buf, st + 12);
                        *sample_count = entry_count;
                    }
                }
                _ => {}
            }
            st += size;
        }
        true
    }

    pub fn audio_track(&self) -> Option<&Mp4Track> {
        for i in 0..self.track_n as usize {
            if self.tracks[i].has_audio {
                return Some(&self.tracks[i]);
            }
        }
        None
    }

    pub fn video_track(&self) -> Option<&Mp4Track> {
        for i in 0..self.track_n as usize {
            if self.tracks[i].has_video {
                return Some(&self.tracks[i]);
            }
        }
        None
    }
}