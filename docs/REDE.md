# Rede — miniport .drv + serviço TCP/IP

Arquitetura (mesmo split do resto do sistema):

| Camada | Onde | Papel |
|---|---|---|
| Miniport (hardware) | `kernel/rust/nete1000` → `/system/driver/net/e1000.drv` | 82540EM (NIC padrão do QEMU): registradores MMIO, rings RX/TX DMA, link, MAC. Polling, sem IRQ. |
| Shim | `kernel/rust/kbase/src/net_shim.rs` | Tabela de exports registrada via `api->net_register`; probe PCI (8086:100E, classe 02). |
| Serviço TCP/IP | `kernel/rust/kbase/src/net.rs` | Thread de serviço do kernel: ARP, ICMP, UDP, TCP, DHCP client. |
| API p/ apps | syscalls 110–121 | socket/bind/connect/send/recv/sendto/recvfrom/listen/accept/close/info/ping (fd de rede = namespace próprio 0..7). |
| Teste/monitor | `user/rust/nettest`, Monitor, topbar | `nettest` roda 1×/boot; Monitor mostra IP/link/contadores; ícone de cabo RJ45 na topbar (verde=online, âmbar=DHCP, cinza+risco=offline). |

Fontes: datasheet Intel 8254x (mapa de registradores/sequência de
reset), cross-check no Linux `drivers/net/ethernet/intel/e1000`
(`e1000_hw.c` reset/EEPROM, `e1000_main.c` setup RCTL/TCTL/TIPG e
comandos de descritor). Pilha IP escrita do zero a partir dos
RFCs (791/792/826/768/793/2131).

## Syscalls

| # | Chamada | Args |
|---|---|---|
| 110 | socket | (kind: 1=stream, 2=dgram) -> fd |
| 111 | bind | (fd, sockaddr*) — `{u32 ip, u16 port, u16 pad}`, ip `(a<<24)\|(b<<16)\|(c<<8)\|d` |
| 112 | connect | (fd, sockaddr*, timeout_ms) |
| 113 | send | (fd, buf, len) -> n |
| 114 | recv | (fd, buf, len, timeout_ms) -> n (0=EOF) |
| 115 | sendto | (fd, buf, len, sockaddr*) |
| 116 | recvfrom | (fd, buf, len, sockaddr_out*, timeout_ms) -> n |
| 117 | listen | (fd) |
| 118 | accept | (fd, sockaddr_out*, timeout_ms) -> novo fd |
| 119 | net_close | (fd) — FIN educado em stream |
| 120 | net_info | (out*) ver `NetInfo` em net.rs |
| 121 | net_ping | (ip, timeout_ms) -> rtt_ms |

## Comportamento

- **DHCP client** no serviço (discover→offer→request→ack, flags de
  broadcast). Sem resposta após ~10 s: fallback estático
  `10.0.2.15/24` gw `10.0.2.2` (default do user-net do QEMU).
- **ARP** com cache de 8 entradas; resolução bloqueante nas
  chamadas (a thread de serviço processa as respostas).
- **TCP**: cliente e servidor (listen/accept), stop-and-wait (um
  segmento não-ack por vez, retransmissão 1 s × 5), MSS 1460 fixo,
  janela anunciada 8192. Sem SACK/opções além do header básico.
- **UDP**: checksums enviados como 0 (válido em IPv4), filas de
  4 datagramas por socket.
- **ICMP**: echo reply automático; `net_ping` casa por id/seq.
- Contadores (pkts/bytes RX/TX) expostos no `net_info` (Monitor).

## Limitações honestas (v1)

- Só IPv4, sem fragmentação IP (payload > MTU é recusado),
  sem IPv6, sem sockets raw, sem TLS, sem opções TCP (SACK/timestamps;
  window scaling não negociado).
- Um único NIC (o primeiro e1000 que casar no probe).
- Polling de 1 ms (latência de µs não é o objetivo; throughput LAN ok).
- NICs reais (Realtek etc.) ainda não têm miniport — só o e1000 do
  QEMU por enquanto.

## Teste no QEMU

```sh
# servidor de eco no host (porta 7777, TCP+UDP) p/ o nettest exercitar:
python3 -c <echo server>   # ou socat/nc conforme disponível

qemu-system-x86_64 ... \
  -device e1000,netdev=n0 -netdev user,id=n0
# log esperado:
#   DRV loaded e1000-net ... [KLOG] E1000: pronto ...
#   [KLOG] NET: DHCP ip=10.0.2.15 ...
#   [KLOG] NETTEST drv=1 link=1 dhcp=1 ip=10.0.2.15 ...
#   [KLOG] NETTEST ping=ok ... udp=ok tcp=ok
#   [KLOG] NETTEST RESULTADO PASS
```

Sem servidor de eco no host, `udp`/`tcp` saem `skip` (honesto) e o
resultado depende de IP + ping ao gateway.
