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

    fn walk(&mut self, buf: &[u8], mut off: usize, end: usize, depth: i32) -> bool {
        if depth > 12 {
            return false;
        }
        while off + 8 <= end {
            let size = rd_u32(buf, off) as usize;
            let typ = [buf[off + 4], buf[off + 5], buf[off + 6], buf[off + 7]];
            if size < 8 || off + size > end {
                break;
            }
            match &typ {
                b"moov" => {
                    self.walk(buf, off + 8, off + size, depth + 1);
                }
                b"trak" => {
                    if self.track_n < 4 {
                        self.parse_trak(buf, off + 8, off + size);
                    }
                }
                _ => {}
            }
            if size == 0 {
                break;
            }
            off += size;
        }
        true
    }

    fn parse_trak(&mut self, buf: &[u8], off: usize, end: usize) {
        let mut tr = off;
        while tr + 8 <= end {
            let size = rd_u32(buf, tr) as usize;
            let typ = [buf[tr + 4], buf[tr + 5], buf[tr + 6], buf[tr + 7]];
            if size < 8 || tr + size > end {
                break;
            }
            match &typ {
                b"mdia" => {
                    self.parse_mdia(buf, tr + 8, tr + size);
                }
                _ => {}
            }
            if size == 0 {
                break;
            }
            tr += size;
        }
    }

    fn parse_mdia(&mut self, buf: &[u8], off: usize, end: usize) {
        let mut md = off;
        let mut timescale = 0u32;
        let mut duration = 0u32;
        let mut handler = [0u8; 4];
        let mut codec = [0u8; 4];
        let mut sample_count = 0u32;

        while md + 8 <= end {
            let size = rd_u32(buf, md) as usize;
            let typ = [buf[md + 4], buf[md + 5], buf[md + 6], buf[md + 7]];
            if size < 8 || md + size > end {
                break;
            }
            match &typ {
                b"mdhd" => {
                    // v0: +8 ver/flags, +12 creation, +16 modification,
                    //     +20 timescale, +24 duration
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
                    self.parse_minf(buf, md + 8, md + size, &mut codec, &mut sample_count);
                }
                _ => {}
            }
            if size == 0 {
                break;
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
    }

    fn parse_minf(&mut self, buf: &[u8], off: usize, end: usize, codec: &mut [u8; 4], sample_count: &mut u32) {
        let mut mn = off;
        while mn + 8 <= end {
            let size = rd_u32(buf, mn) as usize;
            let typ = [buf[mn + 4], buf[mn + 5], buf[mn + 6], buf[mn + 7]];
            if size < 8 || mn + size > end {
                break;
            }
            match &typ {
                b"stbl" => {
                    self.parse_stbl(buf, mn + 8, mn + size, codec, sample_count);
                }
                _ => {}
            }
            if size == 0 {
                break;
            }
            mn += size;
        }
    }

    fn parse_stbl(&mut self, buf: &[u8], off: usize, end: usize, codec: &mut [u8; 4], sample_count: &mut u32) {
        let mut st = off;
        while st + 8 <= end {
            let size = rd_u32(buf, st) as usize;
            let typ = [buf[st + 4], buf[st + 5], buf[st + 6], buf[st + 7]];
            if size < 8 || st + size > end {
                break;
            }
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
            if size == 0 {
                break;
            }
            st += size;
        }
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
