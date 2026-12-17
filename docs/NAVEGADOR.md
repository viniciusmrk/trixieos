# Navegador (v1) + HTTPS

`user/rust/navegador`: janela IronGFX com barra de endereço, botões
Voltar/Reload, renderização de HTML do próprio código, rede pelo
serviço TCP/IP do kernel (syscalls 110–121).

## Rede

- URL: esquema/host/porta/caminho, relativos a partir do documento
  atual (diretório do base), `http://` e `https://`.
- DNS: resolutor UDP/53 próprio (query A, respostas com ponteiro de
  compressão), servidor do `net_info` (DHCP) ou 10.0.2.3.
- HTTP/1.1: `GET`, `Host` (com porta não padrão), `Connection: close`;
  status line, headers (case-insensitive), corpo com `Content-Length`
  implícito pelo EOF, `Transfer-Encoding: chunked`, redirects
  (301/302/303/307/308, até 5 saltos).
- HTML: tags comuns (títulos, parágrafos, listas, `br`, `pre`),
  entidades (`&amp; &lt; &gt; &quot; &nbsp; &#NN;`), `<script>`/
  `<style>`/`<head>` ignorados, links `href` clicáveis (16), quebra de
  linha por palavra. Sem CSS, imagens ou formulários na v1.

## HTTPS (TLS 1.2, `navegador/src/tls.rs`)

Implementação própria (no_std) de TLS 1.2 com
`ECDHE-RSA` e `ECDHE-ECDSA` + `AES_128_GCM_SHA256` (o ServerHello
decide; certificado/chave do servidor RSA ou EC P-256):

- primitivas: SHA-256 (constantes derivadas em runtime), HMAC/PRF,
  AES-128, GCM, X25519 (RFC 7748), RSA PKCS#1 v1.5 e ECDSA P-256
  (FIPS 186-4, verificação);
- handshake: ClientHello (cifras C02B/C02F; grupos x25519 +
  secp256r1 só p/ compatibilidade de cert) →
  ServerHello/Certificate/ServerKeyExchange (assinatura RSA ou
  ECDSA verificada com a chave do cert) /ServerHelloDone →
  CKE → CCS → Finished (ambos os lados verificados);
- records: nonce implícito (salt) + explícito, AAD com o comprimento
  do plaintext, sequência por estado de cifra (recomeça no CCS).

**Modelo de confiança v1 (honesto):** a cadeia de certificados é
verificada de fato (cada cert assinado pelo emissor seguinte, RSA
SHA-256) e o nome do host (SAN dNSName com wildcard de 1 rótulo,
SAN iPAddress para IP literal, fallback CN); a raiz ainda **não é
ancorada** numa lista de CAs confiáveis embutida. O cadeado da barra
indica "handshake + cadeia íntegra", não "CA pública confiável".
Sem TLS 1.3, OCSP/CRL, ou renegociação.

## Limitações e diagnóstico

- Veredito de cada navegação no serial:
  `[KLOG] BROWSER nav <url>` e `[KLOG] BROWSER ok status=<n> bytes=<m>`
  (ou `BROWSER erro ...`) — visível no boot.log.
- Sem JavaScript, CSS, imagens, download, abas, cookie jar.
- Home embutida: `http://www.google.com/` (o redirect p/ https e'
  seguido); clicar na barra de endereco pre-preenche
  `www.google.com` para edicao.

## Testes

- Host (dev): `tls.rs` é copiado num harness std com vetores
  conhecidos (SHA-256, AES FIPS-197, GCM do `cryptography`, X25519
  RFC 7748, certificado self-signed e cadeia CA+leaf assinada por
  `openssl`, adulteração rejeitada) e um handshake real contra
  `openssl s_server` (HTTP cifrado ida e volta).
- QEMU: imagem normal boota com o binário no disco; smoke com home
  apontada para o `s_server` do host (10.0.2.2:4433) via e1000:
  `BROWSER ok status=200 bytes=3735`.
