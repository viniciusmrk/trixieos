# IronC (biblioteca de compressão do TrixieOS)

Compressão/descompressão **DEFLATE/GZIP/ZLIB** em Rust `no_std`, com CRC-32 e Adler-32 — extraída do navegador Web para ser reusada por qualquer app (Web: `Content-Encoding: gzip, deflate`; Arquivos: compactar/descompactar `.gz`).

## O que já oferece
- **Descomprimir**: `inflate_deflate`, `inflate_zlib`, `inflate_gzip`, `decompress_auto` (detecta o formato) — stored + Huffman fixo/dinâmico
- **Comprimir**: `deflate_compress` (LZ77 janela 32 KiB + Huffman fixo, um bloco), `gzip_compress`, `zlib_compress`; variantes `*_stored` (container válido, sem ganho)
- **ZIP**: `zip_write` (deflate/stored por entrada + diretório central), `zip_entries`/`zip_entry_data` (leitura via CD), `decompress_auto_alloc` (aloca pelo trailer gzip)
- **Checksums**: `crc32`/`crc32_update`, `adler32` (tabelas geradas em compile-time, sem alocação na descompressão)
- **ABI C**: funções `ironc_*` (`extern "C"`, retornam tamanho ou -1) + header `include/ironc.h` — apps em C linkam direto (para gerar a `libironc.a`: `crate-type = ["staticlib", "rlib"]` + build com `--features panic-handler`)

## Como usar (Rust)
No `Cargo.toml` do app:
```toml
[dependencies]
ironc = { path = "../ironc" }
```
```rust
let n = ironc::gzip_compress(data, &mut out).expect("buffer");
let m = ironc::decompress_auto(&out[..n], &mut back).expect("formato");
```

## Como usar (C)
```c
#include "ironc.h"
int n = ironc_gzip_compress(src, src_len, dst, ironc_deflate_bound(src_len) + 18);
if (n < 0) { /* sem espaco */ }
uint32_t crc = ironc_crc32(src, src_len);
```

## Limitações atuais (evolução)
- Compressor usa **Huffman fixo** (sem bloco dinâmico): comprime bem texto e dados repetitivos; para ganho máximo, próximo passo é o bloco dinâmico.
- ZIP completo (`zip.rs`): escrita com diretório central (deflate quando encolhe, senão stored) e leitura via CD — usado pelo Arquivos (arquivo/pasta → `.zip`; descompacta `.zip` e `.gz`).
- O inflate do PNG (`web/src/image.rs`) é próprio/streaming e continua como está; unificar depois, se valer a pena.
