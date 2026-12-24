//! ZIP (escrita e leitura via diretório central).
//!
//! Escrita: entradas com método 8 (deflate, via `deflate_compress`)
//! quando isso encolhe, senão método 0 (stored). Leitura: parse do
//! End-of-Central-Directory + diretório central (tamanhos e offsets
//! autoritativos), com `zip_entry_data` inflando cada entrada.
//! Compatível com qualquer extrator ZIP padrão (e vice-versa).

use crate::checksum::crc32;
use crate::inflate::inflate_deflate;
use alloc::vec::Vec;

fn rd16(b: &[u8], o: usize) -> Option<u16> {
    if o + 2 > b.len() { return None; }
    Some((b[o] as u16) | ((b[o + 1] as u16) << 8))
}
fn rd32(b: &[u8], o: usize) -> Option<u32> {
    if o + 4 > b.len() { return None; }
    Some((b[o] as u32) | ((b[o + 1] as u32) << 8) | ((b[o + 2] as u32) << 16) | ((b[o + 3] as u32) << 24))
}
fn wr16(out: &mut [u8], o: usize, v: u16) {
    out[o] = (v & 0xFF) as u8;
    out[o + 1] = ((v >> 8) & 0xFF) as u8;
}
fn wr32(out: &mut [u8], o: usize, v: u32) {
    out[o] = (v & 0xFF) as u8;
    out[o + 1] = ((v >> 8) & 0xFF) as u8;
    out[o + 2] = ((v >> 16) & 0xFF) as u8;
    out[o + 3] = ((v >> 24) & 0xFF) as u8;
}

const DOS_DATE: u16 = 0x21; // 1980-01-01
const FLAGS_UTF8: u16 = 0x0800;

pub struct ZipEntry<'a> {
    /// Caminho dentro do arquivo (use '/' como separador;
    /// caminho terminado em '/' = entrada de diretório).
    pub name: &'a [u8],
    pub data: &'a [u8],
}

struct Central {
    name: alloc::vec::Vec<u8>,
    method: u16,
    crc: u32,
    comp_size: u32,
    uncomp_size: u32,
    local_offset: u32,
    is_dir: bool,
}

/// Escreve um arquivo ZIP completo em `out`.
/// Entradas de diretório: nome terminando em '/'.
pub fn zip_write(entries: &[ZipEntry], out: &mut [u8]) -> Option<usize> {
    if entries.len() > 0xFFFF { return None; }
    let mut centrals: Vec<Central> = Vec::with_capacity(entries.len());
    let mut pos = 0usize;
    for e in entries {
        let name = e.name;
        if name.is_empty() || name.len() > 0xFFFF { return None; }
        let is_dir = name[name.len() - 1] == b'/';
        let data = if is_dir { &[][..] } else { e.data };
        if data.len() > 0xFFFF_FFFFusize { return None; }
        let data_start = pos + 30 + name.len();
        if data_start > out.len() { return None; }
        let crc = crc32(data);
        // tenta deflate; se não encolher (ou falhar), usa stored
        let mut method: u16 = 0;
        let mut comp_size = data.len();
        if !data.is_empty() {
            match crate::deflate::deflate_compress(data, &mut out[data_start..]) {
                Some(n) if n < data.len() => {
                    method = 8;
                    comp_size = n;
                }
                _ => {
                    if data_start + data.len() > out.len() { return None; }
                    out[data_start..data_start + data.len()].copy_from_slice(data);
                    comp_size = data.len();
                }
            }
        }
        if data_start + comp_size > out.len() { return None; }
        // cabeçalho local
        wr32(out, pos, 0x0403_4B50);
        wr16(out, pos + 4, 20);
        wr16(out, pos + 6, FLAGS_UTF8);
        wr16(out, pos + 8, method);
        wr16(out, pos + 10, 0);
        wr16(out, pos + 12, DOS_DATE);
        wr32(out, pos + 14, crc);
        wr32(out, pos + 18, comp_size as u32);
        wr32(out, pos + 22, data.len() as u32);
        wr16(out, pos + 26, name.len() as u16);
        wr16(out, pos + 28, 0);
        out[pos + 30..pos + 30 + name.len()].copy_from_slice(name);
        centrals.push(Central {
            name: name.to_vec(),
            method,
            crc,
            comp_size: comp_size as u32,
            uncomp_size: data.len() as u32,
            local_offset: pos as u32,
            is_dir,
        });
        pos = data_start + comp_size;
    }
    let cd_offset = pos;
    for c in &centrals {
        if pos + 46 + c.name.len() > out.len() { return None; }
        wr32(out, pos, 0x0201_4B50);
        wr16(out, pos + 4, 20); // versão que criou
        wr16(out, pos + 6, 20); // versão necessária
        wr16(out, pos + 8, FLAGS_UTF8);
        wr16(out, pos + 10, c.method);
        wr16(out, pos + 12, 0);
        wr16(out, pos + 14, DOS_DATE);
        wr32(out, pos + 16, c.crc);
        wr32(out, pos + 20, c.comp_size);
        wr32(out, pos + 24, c.uncomp_size);
        wr16(out, pos + 28, c.name.len() as u16);
        wr16(out, pos + 30, 0); // extra
        wr16(out, pos + 32, 0); // comentário
        wr16(out, pos + 34, 0); // disco
        wr16(out, pos + 36, 0); // atributos internos
        wr32(out, pos + 38, if c.is_dir { 0x10 } else { 0 }); // ext. (dir=0x10)
        wr32(out, pos + 42, c.local_offset);
        out[pos + 46..pos + 46 + c.name.len()].copy_from_slice(&c.name);
        pos += 46 + c.name.len();
    }
    let cd_size = pos - cd_offset;
    if pos + 22 > out.len() { return None; }
    wr32(out, pos, 0x0605_4B50);
    wr16(out, pos + 4, 0);
    wr16(out, pos + 6, 0);
    wr16(out, pos + 8, centrals.len() as u16);
    wr16(out, pos + 10, centrals.len() as u16);
    wr32(out, pos + 12, cd_size as u32);
    wr32(out, pos + 16, cd_offset as u32);
    wr16(out, pos + 20, 0);
    pos += 22;
    Some(pos)
}

/// Tamanho máximo seguro para o buffer de `zip_write`.
pub fn zip_bound(entries_total_data: usize, entries_total_name: usize, n_entries: usize) -> usize {
    entries_total_data + (entries_total_data / 8) + 1024
        + entries_total_name * 2 + n_entries * 128
}

pub struct ZipInfo<'a> {
    pub name: &'a [u8],
    pub method: u16,
    pub crc: u32,
    /// Bytes comprimidos da entrada (dentro do arquivo).
    pub data: &'a [u8],
    pub uncomp_size: usize,
}

/// Percorre as entradas do ZIP via diretório central.
/// O callback retorna false para parar. Retorna o total visitado.
pub fn zip_entries<'a>(archive: &'a [u8], cb: &mut dyn FnMut(ZipInfo<'a>) -> bool) -> Option<usize> {
    if archive.len() < 22 { return None; }
    // localiza o End of Central Directory (assinatura PK\x05\x06)
    let scan_min = archive.len().saturating_sub(22 + 65536);
    let mut eocd: Option<usize> = None;
    let mut i = archive.len() - 22;
    loop {
        if archive[i..i + 4] == [0x50, 0x4B, 0x05, 0x06] { eocd = Some(i); break; }
        if i == scan_min { break; }
        i -= 1;
    }
    let eocd = eocd?;
    let total = rd16(archive, eocd + 10)? as usize;
    let mut p = rd32(archive, eocd + 16)? as usize; // offset do CD
    let mut count = 0usize;
    for _ in 0..total {
        if p + 46 > archive.len() { return None; }
        if archive[p..p + 4] != [0x50, 0x4B, 0x01, 0x02] { return None; }
        let method = rd16(archive, p + 10)?;
        let crc = rd32(archive, p + 16)?;
        let comp_size = rd32(archive, p + 20)? as usize;
        let uncomp_size = rd32(archive, p + 24)? as usize;
        let name_len = rd16(archive, p + 28)? as usize;
        let extra_len = rd16(archive, p + 30)? as usize;
        let comment_len = rd16(archive, p + 32)? as usize;
        let local_off = rd32(archive, p + 42)? as usize;
        if p + 46 + name_len > archive.len() { return None; }
        let name = &archive[p + 46..p + 46 + name_len];
        // dados: a partir do cabeçalho local (campos podem diferir)
        if local_off + 30 > archive.len() { return None; }
        if archive[local_off..local_off + 4] != [0x50, 0x4B, 0x03, 0x04] { return None; }
        let lname = rd16(archive, local_off + 26)? as usize;
        let lextra = rd16(archive, local_off + 28)? as usize;
        let data_start = local_off + 30 + lname + lextra;
        if data_start + comp_size > archive.len() { return None; }
        let data = &archive[data_start..data_start + comp_size];
        count += 1;
        if !cb(ZipInfo { name, method, crc, data, uncomp_size }) { break; }
        p += 46 + name_len + extra_len + comment_len;
    }
    Some(count)
}

/// Descomprime uma entrada (método 0 = stored, 8 = deflate).
pub fn zip_entry_data(method: u16, comp: &[u8], out: &mut [u8]) -> Option<usize> {
    match method {
        0 => {
            if out.len() < comp.len() { return None; }
            out[..comp.len()].copy_from_slice(comp);
            Some(comp.len())
        }
        8 => inflate_deflate(comp, out),
        _ => None,
    }
}
