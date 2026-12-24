/* IronC - biblioteca de compressao do TrixieOS (deflate/gzip/zlib)
 * API C: todas as funcoes de (des)compressao retornam o numero de
 * bytes escritos ou -1 em erro. Buffers sao do chamador; nenhum
 * alocador e' tocado. Linke com a staticlib gerada pela crate
 * `ironc` (user/rust/ironc).                                   */
#pragma once

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* 0x00010000 = versao 1.0.0 */
uint32_t ironc_version(void);

uint32_t ironc_crc32(const uint8_t *data, size_t len);
uint32_t ironc_adler32(const uint8_t *data, size_t len);

/* Descompressao. dst_cap e' o espaco util em dst. */
int ironc_inflate_deflate(const uint8_t *src, size_t src_len, uint8_t *dst, size_t dst_cap);
int ironc_inflate_zlib(const uint8_t *src, size_t src_len, uint8_t *dst, size_t dst_cap);
int ironc_inflate_gzip(const uint8_t *src, size_t src_len, uint8_t *dst, size_t dst_cap);
/* Detecta gzip/zlib/deflate puro e descomprime. */
int ironc_decompress_auto(const uint8_t *src, size_t src_len, uint8_t *dst, size_t dst_cap);

/* Compressao (LZ77 + Huffman fixo; gzip/zlib com trailer correto). */
int ironc_deflate(const uint8_t *src, size_t src_len, uint8_t *dst, size_t dst_cap);
int ironc_gzip_compress(const uint8_t *src, size_t src_len, uint8_t *dst, size_t dst_cap);
int ironc_zlib_compress(const uint8_t *src, size_t src_len, uint8_t *dst, size_t dst_cap);

/* Capacidade segura de dst para ironc_deflate (gzip: +18, zlib: +6). */
size_t ironc_deflate_bound(size_t input_len);

#ifdef __cplusplus
}
#endif
