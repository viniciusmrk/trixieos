# USB — Referência UHCI (mapa de registradores e estruturas, extraído da spec)

Fonte primária: **Intel, "Universal Host Controller Interface (UHCI) Design Guide",
Revision 1.1, March 1996** (order number 297650-002), 47 págs.
PDF local: `docs/uhci/Intel-UHCI-Design-Guide-1.1.pdf`
(sha256 `ce6e77ffbb03e320a4407424d3f485a6cb450b20fde4185a6c67ef808ec223c2`, 524.648 bytes).

> **Nota de proveniência (ticket #5-E0):** o ticket pediu a "rev. 1.2 (1997/1999)".
> Essa revisão **não existe publicamente** — a tabela de histórico de revisões da
> própria spec (p. vi impr. / PDF 6) encerra em 1.1 (v1.0 nov/1995; v1.1 21/mar/1996),
> a página do Intel Literature Center (© 1997) oferece somente `uhci11d.pdf`, a lista
> de specs do usb.org e todas as referências da indústria (HP, TCG, OSDev, Wikipedia,
> patentes) citam UHCI **1.1**. Detalhes e evidências na seção "Proveniência" no fim.
> 1.1 é a revisão final publicada — é nela que Linux `uhci-hcd`, FreeBSD, QEMU etc.
> se baseiam. Este REF cita **apenas o que está no PDF**; nada de memória/modelo.
>
> Citação no texto: `(§x.y.z, p. N)` = página impressa do documento;
> a página do PDF é `N + 6` (capa=PDF 1 … p.41 impr.=PDF 47).

---

## 1. Mapa de registradores I/O (Table 2, §2, p. 10 / PDF 16)

Notação de acesso (§2, p. 10): **RO** = só leitura; **R/W** = leitura/escrita;
**R/WC** = *Read/Write Clear* — escrita de **1 limpa o bit** (zera o bit),
escrita de 0 não tem efeito. (É o "write-1-to-clear" da spec.)

Registradores de 16 bits são **word-writeable apenas**: escritas de byte têm
efeito imprevisível (nota ** da Table 2; repetido em FRNUM e PORTSC).

| Offset I/O | Mnemônico | Registro | Acesso | Tamanho | Default |
|---|---|---|---|---|---|
| Base + (00−01h) | USBCMD | USB Command | R/W | 16 bits | 0000h |
| Base + (02−03h) | USBSTS | USB Status | **R/WC** | 16 bits | 0000h |
| Base + (04−05h) | USBINTR | USB Interrupt Enable | R/W | 16 bits | 0000h |
| Base + (06−07h) | FRNUM | Frame Number | R/W (só word-write) | 16 bits | 0000h |
| Base + (08−0Bh) | FRBASEADD¹ | Frame List Base Address | R/W | 32 bits | indefinido |
| Base + 0Ch | SOFMOD | Start Of Frame Modify | R/W | 8 bits | 40h |
| Base + (10−11h) | PORTSC1 | Port 1 Status/Control | **R/WC** (só word-write) | 16 bits | 0080h |
| Base + (12−13h) | PORTSC2 | Port 2 Status/Control | **R/WC** (só word-write) | 16 bits | 0080h |

¹ A Table 2 (p. 10) grava "FRBASEADD"; o §2.1.5 (p. 15) título "FLBASEADD —
FRAME LIST BASE ADDRESS REGISTER". Mesmo registrador, dois nomes na spec.

O "Base" vem do registro PCI de configuração **USBBASE** (offset 20−23h, §2.2.2,
p. 19). Outros regs PCI (§2.2, p. 19): **CLASSC** (09−0Bh, RO, default 010180h:
base class 0Ch=Serial Bus, sub-class 03h=USB host controller, PI 00h) e
**SBRN** (60h, RO, release number da spec USB: 00h=pre-1.0, 10h=1.0).

**Bits write-1-to-clear na spec:**
- **USBSTS**: registro inteiro é R/WC — "Software sets a bit to 0 in this
  register by writing a 1 to it" (§2.1.2, p. 13).
- **PORTSC**: bits **3** (Port Enable/Disable Change) e **1** (Connect Status
  Change) são R/WC — "Software clears this bit by writing a 1 to it"
  (§2.1.7, pp. 16−17).
- USBCMD/USBINTR/FRNUM/FLBASEADD/SOFMOD: sem bits W1C.

Aviso geral (§2.1, p. 11): bits R/W que mudam estado de porta **leem de volta o
estado atual da porta**, não o último valor escrito (permite poll). Host
Controller Reset, Global Reset ou Port Reset **terminam imediatamente uma
transferência e desabilitam a porta** — afeta USBCMD bit [4] (FGR) e PORTSC
bits [12,6,2].

---

## 2. Registradores em detalhe

### 2.1 USBCMD — USB Command (§2.1.1, pp. 11−12 / PDF 17−18)

| Bit | Nome | Descrição (resumo fiel) |
|---|---|---|
| 15:8 | — | Reservado |
| 7 | MAXP | Max Packet para **bandwidth reclamation** full-speed: 1=64 bytes, 0=32 bytes. Pacote de reclamation maior que o programado e executado na janela crítica do fim do frame ⇒ **Babble** ⇒ endpoint stallado. Software deve garantir que pacotes sujeitos a reclamation caibam nesse limite |
| 6 | CF | Configure Flag: HCD seta como **última ação** de configuração; **sem efeito no hardware** (semáforo para software) |
| 5 | SWDBG | Software Debug: 1=modo debug — HC limpa Run/Stop após **cada transação** (single-step). Só manipular com HC parado (HCHalted=1) |
| 4 | FGR | Force Global Resume: 1=HC envia Global Resume no USB. SW limpa após **20 ms**; transição 1→0 faz a porta enviar low-speed EOP; bit fica 1 até EOP completar. HC seta este bit a 1 quando detecta resume (connect/disconnect/K-state) em global suspend |
| 3 | EGSM | Enter Global Suspend: 1=suspend global (nenhuma transação; HC ainda recebe resume e interrupta). **Run/Stop (bit 0) deve estar 0 antes de setar EGSM**. SW limpa junto com FGR=0 ou depois |
| 2 | GRESET | **Global Reset**: HC envia reset global no USB e reseta **toda a lógica, incluindo registradores internos do hub** (ao estado de power-on). SW limpa o bit após **mínimo de 10 ms** (Chapter 7 da USB Spec). Chip Hardware Reset = mesmo efeito sem enviar reset no USB |
| 1 | HCRESET | **Host Controller Reset**: reseta timers/contadores/state machines internos; **transação em andamento é imediatamente terminada**; o **próprio HC limpa o bit** ao terminar. Afeta PORTSC bits [8,3:0] de cada porta; reseta a state machine Connect/Disconnect ⇒ desconexão "virtual" ⇒ porta desabilita; PORTSC bits 1 e 3 setam, bit 8 reseta; ~**64 bit times** após HCRESET→0, connect/low-speed detect atualizam PORTSC bits 0 e 8 |
| 0 | RS | **Run/Stop**: 1=executa o schedule; 0=termina a transação corrente e para (HC indica via HCHalted). HC **limpa este bit** em erro fatal: consistency check failure, PCI Bus error |

Table 4 (p. 12) — interação SWDBG×Run/Stop: com SWDBG=0 e RS 0→1, execução
recomeça **do Start Of Frame** usando o frame list pointer do FRNUM atual (com
RS=0 o FRNUM pode ser reprogramado; o contador de frame 1 ms é resetado).
Com SWDBG=1, RS=1 executa **um TD** e o HC limpa RS (single step; HCHalted seta
ao parar). Fora do debug mode, RS=0 **sempre reseta o contador SOF** — ao setar
RS=1 o HC recomeça do frame apontado pelo FRNUM, não de onde parou (p. 13).

§2.1.1.1 (pp. 12−13) dá o procedimento numerado de entrada/saída do **modo
debug/single-step** (parar HC → setar SWDBG → loop: RS=1, executar TD, checar
HCHalted, checar resultado → limpar SWDBG → restaurar schedule → RS=1).

### 2.2 USBSTS — USB Status (§2.1.2, pp. 13−14 / PDF 19−20) — R/WC

| Bit | Nome | Descrição |
|---|---|---|
| 15:6 | — | Reservado |
| 5 | HCHalted | HC seta=1 quando parou após RS=0 (por software ou hardware: debug mode ou erro interno) |
| 4 | Host Controller Process Error | Erro fatal: **consistency check failure** ao processar TD (ex.: PID ilegal). HC **limpa Run/Stop** e gera interrupt (mascarável? não — ver §4: erros fatais não mascaráveis) |
| 3 | Host System Error | Erro fatal em acesso do sistema host (PCI parity error, master abort, target abort). HC limpa Run/Stop e gera interrupt |
| 2 | Resume Detect | HC seta=1 ao receber RESUME de device; válido só em global suspend (USBCMD bit 3=1) |
| 1 | USB Error Interrupt | Transação terminou com erro (ex.: error counter underflow). Se o TD também tinha IOC, bits 0 e 1 setam juntos |
| 0 | USB Interrupt (USBINT) | TD com **IOC** completou; ou **short packet** detectado (ActLen < MaxLen) com SPD habilitado no TD |

### 2.3 USBINTR — USB Interrupt Enable (§2.1.3, p. 14 / PDF 20)

| Bit | Enable |
|---|---|
| 3 | Short Packet Interrupt Enable |
| 2 | Interrupt On Complete (IOC) Enable |
| 1 | Resume Interrupt Enable |
| 0 | Timeout/CRC Interrupt Enable |

Erros fatais (USBSTS bit 4) **não podem ser desabilitados**. Fontes desabilitadas
ainda aparecem em USBSTS (polling).

### 2.4 FRNUM — Frame Number (§2.1.4, p. 14 / PDF 20)

- Bits [10:0]: frame number atual (inclusive no SOF packet); incrementa no fim
  de cada frame (~1 ms). Bits **[9:0]** são o **índice atual do Frame List**,
  correspondendo aos sinais de endereço de memória [11:2].
- **Só word-write**; **não gravável** a não ser com HC parado (HCHalted=1);
  escrita com Run/Stop=1 é ignorada.

### 2.5 FLBASEADD — Frame List Base Address (§2.1.5, p. 15 / PDF 21)

- 32 bits. HCD carrega **antes** de iniciar a execução do schedule.
- Bits [31:12] = endereço base (sinais de memória [31:12]); bits [11:0] devem
  ser escritos 0 ⇒ **alinhamento de 4 Kbyte**; os 2 bits menos significativos
  sempre 00 ⇒ entradas da lista alinhadas em DWORD ⇒ **1024 entradas**.
- Combinado com o contador de frame, faz o HC andar pela Frame List em sequência.

### 2.6 SOFMOD — Start Of Frame Modify (§2.1.6, p. 15 / PDF 21)

- Registro de **1 byte** (bits 6:0 usados; bit 7 reservado), default **40h** (64).
- SOF cycle time (períodos do clock SOF por frame) = **11936 + valor**; default
  64 ⇒ 12000 ⇒ frame de 1 ms com clock de 12 MHz. Faixa programável: 0…127
  (11936…12063 clocks de 12 MHz).
- Valor tem efeito **a partir do frame seguinte**. Inicializado pela BIOS
  (depende da precisão do clock); SW pode reprogramar a qualquer momento.
- **Resetado por Host Controller Reset ou Global Reset** — software deve manter
  cópia do valor para reprogramar.

### 2.7 PORTSC1/PORTSC2 — Port Status and Control (§2.1.7, pp. 16−17 / PDF 22−23)

Default 0080h; word-write only. Após Power-up/Global/Host Controller reset, o
estado inicial da porta é: **nenhum device conectado, porta desabilitada, linha
em 00 (single-ended zero)**; se houver device, a transição para "attached" pode
levar até **64 bit times** do USB.

| Bit | Nome | Acesso | Descrição |
|---|---|---|---|
| 15:13 | — | — | Reservado, escrever 0 |
| 12 | Suspend | R/W | 1=porta em suspend (bloqueia propagação downstream, exceto resets SE0; sensível a resume). Não escrever 1 se global suspend ativo (USBCMD bit 3). Codificação de estado do hub com bit 2: **[12,2]: x0=Disable, 01=Enable, 11=Suspend** |
| 11:10 | — | — | Reservado |
| 9 | Port Reset | R/W | 1=porta em reset (desabilitada, envia reset signaling USB). SW deve garantir a duração correta do reset (USB Spec) |
| 8 | Low Speed Device Attached | RO | 1=device low-speed conectado; 0=full-speed |
| 7 | — | RO | Reservado, lê 1 |
| 6 | Resume Detect | R/W | 1=resume detectado/driven na porta. SW escreve 1 para forçar resume signaling; HC seta ao detectar J→K com porta em suspend. Escrever 0 (de 1) faz a porta enviar low-speed EOP; bit fica 1 até EOP completar |
| 5:4 | Line Status | RO | Níveis lógicos de D+ (bit 4) e D− (bit 5); atualizado em EOF2 |
| 3 | Port Enable/Disable Change | **R/WC** | 1=mudou estado enabled/disabled (root hub: seta só em disable por disconnect ou condições em EOF2). Limpa com escrita de 1 |
| 2 | Port Enabled/Disabled | R/W | 1=habilita, 0=desabilita. Só software habilita; fault (disconnect etc.) ou software desabilitam. Estado só muda quando a porta realmente muda (pode atrasar se houver transação em curso) |
| 1 | Connect Status Change | **R/WC** | 1=mudou o Current Connect Status (bit 0); hub seta para qualquer mudança mesmo sem software limpar. Limpa com escrita de 1 |
| 0 | Current Connect Status | RO | 1=device presente; reflete o estado atual da porta |

§2.1.7.1 (pp. 17−18, Tables 5−6): comportamento em resume/conect/disconnect
com e sem global suspend. Regras de terminação de resume: **bits de suspend e
resume devem ser escritos 0 juntos na mesma escrita, ou o suspend 0 depois do
resume 0**, para o SE0 correto; HC suspenso: USBCMD bits 3 e 4 → 0; porta
suspensoa: PORTSC bits 6 e 12 → 0; se a porta suspensa é a fonte do resume em
HC globalmente suspenso, limpar os bits do HC **antes** dos da porta.

---

## 3. Frame List e formato do ponteiro (§1.2.1 p. 5, §3.1 p. 20 / PDF 11, 26)

- Frame List: array de **até 1024 entradas** (1 por frame de 1 ms), **4-Kbyte
  aligned** (1 página); cada entrada = 1 DWORD. HC **não atualiza** campos da
  Frame List — só o HCD gerencia (§1.2.1, p. 5).
- HC acessa via FLBASEADD (base) + Frame Counter (índice) (§1.2.1, p. 5).
- Ao início de cada frame, HC segue link pointers a partir da entrada atual,
  pausa para executar TDs e **para quando o frame expira** (ou bit T em
  execução horizontal) (§1.2, p. 5).

**Frame List Pointer (DWORD) — §3.1.1, p. 20:**

```
 31                              4  3  2  1  0
+--------------------------------+--+--+--+--+
|      Frame List Pointer (FLP) | 0| 0| Q| T|
+--------------------------------+--+--+--+--+
```

| Bits | Campo | Significado |
|---|---|---|
| 31:4 | FLP | Endereço do **primeiro data object** do frame (sinais de memória [31:4]) |
| 3:2 | — | Reservado, escrever 0 |
| 1 | **Q** (QH/TD Select) | 1=aponta QH; 0=aponta TD |
| 0 | **T** (Terminate) | 1=frame **vazio** (ponteiro inválido); 0=ponteiro válido (QH ou TD) |

> **Atenção (correção ao ticket):** o bit **Vf não existe no ponteiro da Frame
> List**. O Vf (Vertical/Depth-first flag) está apenas no **link pointer do TD**
> (§3.2.1, p. 21, bit 2) e rege a travessia depth-first vs breadth-first dentro
> de filas (§1.2.3, p. 6; §3.4.2, p. 32).

---

## 4. Transfer Descriptor (TD) — §3.2, pp. 20−25 / PDF 26−31

- TDs **sempre alinhados em 16 bytes**; estrutura básica de **32 bytes**
  (Figure 7, p. 21); os **últimos 4 DWORDs são reserv a software** (§3.2.5,
  p. 25). Todos os TDs têm o mesmo formato; os 4 tipos de transfer diferem
  apenas por bits de controle (§3.2, p. 20).
- HC faz **consistency checks** em campos do TD; falência ⇒ HC para
  imediatamente e emite interrupt **não mascarável** (§3.2, p. 20).
- HC pode atualizar campos do TD durante a execução, mantendo estado
  consistente (§1.2.2, p. 5).

**Figure 7 (p. 21) — layout genérico:**

```
DWORD 0 (00-03h): Link Pointer [31:4] | 0 | Vf | Q | T
DWORD 1 (04-07h): R[31:30] SPD[29] C_ERR[28:27] LS[26] ISO[25] IOC[24]
                  Status[23:16] R[15:11] ActLen[10:0]
DWORD 2 (08-0Bh): MaxLen[31:21] R[20] D[19] EndPt[18:15] DevAddr[14:8] PID[7:0]
DWORD 3 (0C-0Fh): Buffer Pointer [31:0]
DWORDs 7:4       : reserved for software
```

### 4.1 DWORD 0 — TD Link Pointer (§3.2.1, p. 21)

| Bits | Campo | Significado |
|---|---|---|
| 31:4 | LP | Aponta outro **TD ou QH** ([31:4]) |
| 3 | — | Reservado, deve ser 0 |
| 2 | **Vf** | Depth/Breadth Select: 1=depth-first, 0=breadth-first. Válido **só para TDs em fila**: depth-first ⇒ processa o próximo item da **mesma fila** em vez de trocar de fila |
| 1 | **Q** | 1=aponta QH; 0=aponta TD |
| 0 | **T** | 1=link pointer inválido. Em contexto de fila: não há mais entradas válidas na fila. Fora de fila: **último TD do frame** |

### 4.2 DWORD 1 — TD Control and Status (§3.2.2, pp. 22−23)

| Bits | Campo | Significado |
|---|---|---|
| 31:30 | — | Reservado |
| 29 | **SPD** | Short Packet Detect: se 1 e o pacote é **input**, **em fila**, e completa com actual length < max length ⇒ TD marcado inactive, QH **não** atualizado, USBINT setado no fim do frame (interrupt se habilitado). Com erro (babble/FIFO) short packet não é reportado; comportamento indefinido fora de filas ou em output |
| 28:27 | **C_ERR** | Contador down de 2 bits de erros: 00=sem limite, 01=1 erro, 10=2, 3=3. HC decrementa e reescreve se a transação falhar; ao chegar a 0 ⇒ TD inactive + bits "Stalled" e de erro setados. Decrementa em: CRC, Timeout, Data Buffer, Bitstuff. **Não** decrementa em NAK; Babble e Stall **desativam o TD automaticamente** (sem decrementar). 0 programado por HCD ⇒ sem contagem, retries ilimitados. (§4.1.1, p. 35: HCD inicializa C_ERR=3 para todos os tipos exceto isócrono) |
| 26 | **LS** | Low Speed Device: 1=device 1.5 Mb/s. Restrições de placement no schedule (§1.3). Se a porta do root hub tem device full-speed e LS=1, HC envia **low-speed preamble** antes do PID |
| 25 | **ISO** | Isochronous Select: 1=TD isócrono. TDs isócronos são **sempre marcados inactive após execução**, independentemente do resultado; sem retry |
| 24 | **IOC** | Interrupt on Complete: interrupt no fim do **frame** em que o TD executou — mesmo se o TD já estava inactive quando fetchado (nenhuma transação no USB) |
| 23 | **Active** | SW seta=1 para habilitar execução; HC limpa=0 ao completar a transação (ou ao receber STALL handshake). TD inactive ⇒ não executa quando encontrado de novo |
| 22 | **Stalled** | HC seta: erro sério no device/endpoint (babble, contador de erro zerou, ou STALL handshake). Sempre acompanhado de Active=0. STALL em SETUP ⇒ também reporta Time Out Error |
| 21 | **Data Buffer Error** | Overrun (HC não acompanha reception) ou underrun (não suprime dados rápido o bastante). ActLen≠MaxLen. Underrun: HC transmite CRC incorreto (invalidando dados no endpoint) e deixa TD active (salvo contador zerado). Overrun: HC força timeout no USB |
| 20 | **Babble** | HC seta (e também Stalled, bit 22). Babble é fatal para a transfer: **termina imediatamente o frame atual**, nenhum TD seguinte executa; execução retoma no próximo frame list index |
| 19 | **NAK** | HC recebeu NAK. NAK em SETUP ⇒ também Time Out Error |
| 18 | **CRC/Time Out** | Sem resposta do device no tempo do protocolo, ou CRC errado nos dados recebidos. Em OUT/SETUP: timeout da resposta; em IN: CRC do received data, ou NAK/STALL em resposta a SETUP |
| 17 | **Bitstuff Error** | Fluxo recebido com mais de 6 uns consecutivos |
| 16 | — | Reservado |
| 15:11 | — | Reservado |
| 10:0 | **ActLen** | Escrito pelo **HC** ao concluir a transação: bytes efetivamente transferidos (integridade de dados). Codificado como "n−1"
(ver MaxLen) |

### 4.3 DWORD 2 — TD Token / Packet Header (§3.2.3, p. 24)

| Bits | Campo | Significado |
|---|---|---|
| 31:21 | **MaxLen** | Máximo de bytes de dados (sem PID/CRC). Encoding: 0x000=1 byte … 0x3FE=1023, 0x3FF=1024, … 0x4FF=1280 (maior pacote teoricamente garantido no frame; a USB Spec permite até 1023), **0x7FF=0 bytes (NULL data packet)**. Valores 500h−7FEh são **ilegais ⇒ consistency check failure**. OUT: terminal count de fetch; IN: máximo que o device deve enviar — exceder ⇒ **BABBLE** |
| 20 | — | Reservado |
| 19 | **D** | Data Toggle: qual data PID enviar/esperar (0=DATA0, 1=DATA1). **Deve ser 0 para TDs isócronos** (USB Spec §8.6) |
| 18:15 | **EndPt** | Endpoint (4 bits, 16 endpoints por device) |
| 14:8 | **Device Address** | Address do device |
| 7:0 | **PID** | Só **IN (69h), OUT (E1h), SETUP (2Dh)** permitidos; outro valor ⇒ consistency check failure ⇒ halt imediato do HC. Bits [3:0] = complemento de [7:4] |

### 4.4 DWORD 3 — TD Buffer Pointer (§3.2.4, p. 25)

Bits [31:0]: endereço do buffer de dados; buffer deve ter ao menos MaxLen bytes;
**pode estar byte-aligned**. TD pode não ter buffer (NULL data, §1.2.2 p. 5).

---

## 5. Queue Head (QH) — §3.3, pp. 25−26 / PDF 31−32

- QH organiza TDs **não-isócronos** (interrupt, control, bulk) em filas —
  "Q Context" = QH + lista de TDs associada (§1.2.3, p. 6).
- **Alinhamento: 16 bytes** (§3.3, p. 25); organizado como **dois DWORDs
  contíguos** (§3.4.2, p. 31).
- Filas podem ser acessadas direto de uma entrada da Frame List, do último TD
  de uma lista isócrona, ou de um Q Context anterior (§1.2.3, p. 6).
- Ordem de serviço: **interrupt primeiro, depois control, e se sobrar tempo,
  bulk** (§1.2.3, p. 6).
- Transferências em fila que falham **podem ser retentadas** (§1.2.3, p. 6).

**Figure 8 (p. 25) — layout:**

```
DWORD 0 (00-03h): Queue Head Link Pointer [31:4] | 0 | 0 | Q | T   (horizontal)
DWORD 1 (04-07h): Queue Element Link Pointer [31:4]| 0 | R | Q | T  (vertical)
```

### 5.1 DWORD 0 — Queue Head Link Pointer, QHLP (§3.3.1, p. 25)

| Bits | Campo | Significado |
|---|---|---|
| 31:4 | QHLP | Endereço do **próximo data object na lista horizontal** ([31:4]) |
| 3:2 | — | Reservado, escrever 0 |
| 1 | **Q** | 1=próximo é QH; 0=próximo é TD |
| 0 | **T** | 1=**último QH** (pointer inválido): se há TDs ativos nesta fila, são os últimos a executar no frame |

### 5.2 DWORD 1 — Queue Element Link Pointer, QELP (§3.3.2, p. 26)

| Bits | Campo | Significado |
|---|---|---|
| 31:4 | QELP | Endereço do **próximo TD (ou QH) nesta fila** — o elemento "Top" ([31:4]) |
| 3 | — | Reservado, deve ser 0 |
| 2 | — | Reservado, **sem impacto na operação** (pode variar como efeito colateral do update do QELP) |
| 1 | **Q** | 1=aponta QH; 0=aponta TD. Em entradas de fila tipicamente 0 |
| 0 | **T** | 1=**fila vazia** (nenhum TD válido). HCD com novas entradas sobrescreve com ponteiro de TD |

O QHLP pode apontar para outro QH (novo Q Context; o Q Context anterior fica
NULL — HC não atualiza o vertical pointer dele) — §3.4.2, p. 31, Figure 11.

### 5.3 Travessia e advance criteria (§3.4.2, pp. 31−34 / PDF 37−40)

- O HC só **avança a fila** quando o status da execução do elemento Top
  satisfaz os *advance criteria* (Table 8, p. 32): em IN/OUT com dados
  (non-NULL) **ou** NULL ⇒ avança a fila; em erro/NAK ⇒ **retenta o elemento**
  (fila não avança — "a fila NUNCA avança em error completion, mesmo com error
  count esgotado", p. 32).
- Ao satisfazer criteria: o link pointer do TD executado é **escrito de volta
  no QELP do QH** (auto-advance).
- **Breadth-first (default, Vf=0)**: executa só o elemento Top de cada fila;
  path: QH(QELP)→TD→write-back QH(QELP)→QH(QHLP). Também é o path quando a
  transação falha os criteria.
- **Depth-first (Vf=1)**: com criteria satisfeitos, segue o link pointer do TD
  para o próximo item **da mesma fila**.
- HC **cacheia o QH** internamente e entra em "Q-context" (precisa saber qual
  QH atualizar e como travessar a Frame List) — p. 32.
- **Table 9 (pp. 33−34)**: tabela de decisão completa da travessia (12 linhas,
  combinando Q-context, QH.Q/QH.T, QE.Q/QE.T, TD.Vf/Q/T ⇒ ação do HC).
  **Figure 12 (p. 34)**: state diagram de list-walking derivado da Table 9.
- Algoritmo genérico de execução de TD (10 passos) em §3.4.1.1, pp. 27−28;
  processamento isócrono (5 passos, §3.4.1.2, p. 28); processamento
  bulk/control/interrupt (11 passos, §3.4.1.3, p. 29): fetch QH → checa entry
  ativa → segue QELP → executa TD → update status → sucesso: inactive +
  write-back do LP no QELP (Vf=1 ⇒ continua na fila) → senão segue QHLP
  (T=1 ⇒ idle até o frame de 1 ms expirar).

---

## 6. Scheduling, FSBR e o "schedule assíncrono"

### 6.1 Termos — o que a spec diz e o que NÃO diz

- **"Full Speed Bandwidth Reclamation" (FSBR)**: §1.3 e §1.3.1, pp. 7−8.
- O termo **"async schedule" não aparece em lugar algum desta spec** (é
  terminologia EHCI/OHCI). O equivalente UHCI é a **cadeia horizontal de QHs
  (filas interrupt → control → bulk)** executada por último no frame, com
  reclamation de banda (§1.2.3, p. 6; §1.3, p. 7; §3.4.2, pp. 31−34).

### 6.2 Regras de scheduling (§1.3, p. 7)

- HCD monta as estruturas para dar **prioridade máxima a isócrono**: até
  **90%** da banda do frame para isócrono+interrupt e até **10%** para
  control; o restante pode ser reclamado para control e bulk.
- Frame List tem até 1024 entradas; cada entrada aponta para a **primeira
  estrutura** do frame; 1024×4 B = 4096 B (uma página).
- Control e bulk são agendados **por último** para permitir reclamation em USB
  pouco carregado; **control tem prioridade sobre bulk**; software garante
  ≥10% da banda para control.
- **Reclamation só existe para control/bulk full-speed.** Control low-speed: o
  software deve agendá-lo de modo a **garantir conclusão no frame corrente**.
  Bulk low-speed **não é permitido** pela USB Spec.
- Se há control/bulk full-speed no schedule, **o último QH aponta de volta ao
  início das filas full-speed control e bulk** para permitir reclamation;
  enquanto houver tempo no frame, as filas continuam sendo processadas.
  Sem reclamation: o último QH tem **bit T setado** ⇒ HC espera o início do
  próximo frame.
- Fluxo isócrono é sempre **horizontal** (Figure 4, p. 6): TDs isócronos
  linkados até o fim da lista; **o último TD isócrono aponta para um QH** —
  é assim que a porção "não-isócrona" (as filas) é alcançada a partir da
  Frame List. TDs isócronos não concluídos a tempo **não são retentados**
  (§1.2.2, p. 5).

### 6.3 Mecânica do FSBR no hardware (§1.3.1, p. 7 + Figure 5, p. 8)

- O HC usa um ponto **preSOF** (32 ou 64 bytes antes do fim do frame, conforme
  **MAXP**, bit 7 do USBCMD) para decidir se há tempo de executar a próxima
  transação do tamanho programado — maximiza eficiência reclamando tempo
  ocioso em pacotes de até 32/64 bytes.
- Pacotes sujeitos a reclamation **não podem ser maiores** que o valor
  programado em USBCMD bit 7; maiores que isso, o software deve garantir banda
  para concluí-los no frame.
- **Case A**: preSOF já ocorreu quando o HC sai da fase de status update ⇒ HC
  **não fetcha** o próximo comando neste frame.
- **Case B**: preSOF ocorre durante o fetch do TD (ou no primeiro fetch de data
  de até 32 bytes) ⇒ comando **abortado**, nenhum dado escrito na memória.
- **Case C**: transação já iniciou antes do preSOF ⇒ roda até o fim, mas é o
  **último TD** do frame.
- Consequência de usar pacote de reclamation maior que MAXP: **Babble** na
  janela crítica do fim do frame ⇒ endpoint stallado (§2.1.1 bit 7, p. 11).

### 6.4 Execução do schedule (§3.4.1, pp. 26−27)

- HCD programa endereço da Frame List + índice (FRNUM) e seta Run/Stop; HC
  processa uma entrada por vez (sem precluir prefetch).
- Entrada da Frame List: bit 0 (T) = validade do ponteiro; bit 1 (Q) = TD ou
  QH; resto = ponteiro. Frame com isócrono ⇒ entrada aponta TD; sem isócrono ⇒
  aponta QH ou entrada inválida (T=1).
- HC fetcha a **próxima entrada da Frame List quando o frame de 1 ms expira**.
  Isócronos não processados no frame são aposentados por software sem execução.

---

## 7. Resets (global, host controller, porta)

Sequência/comportamento **conforme a spec** (cada item com fonte):

1. **Parar o HC**: RS (USBCMD bit 0)=0 ⇒ HC termina a transação corrente e
   para; confirmar via **HCHalted** (USBSTS bit 5) (§2.1.1 bit 0, p. 12;
   §2.1.1.1 passo 1, p. 13). Com RS=0 o FRNUM pode ser reprogramado; o
   contador de frame 1 ms é resetado (§2.1.1 Table 4, p. 12; p. 13).
2. **Host Controller Reset — HCRESET** (USBCMD bit 1, §2.1.1, p. 12): HC
   reseta timers/contadores/state machines; transação em andamento é
   **imediatamente terminada**; o **próprio HC limpa o bit** ao concluir.
   Efeitos em hub: PORTSC bits [8,3:0] de cada porta; connect/disconnect state
   machine resetada ⇒ "desconexão virtual" ⇒ porta desabilitada; PORTSC bits 1
   e 3 setam, bit 8 reseta; ~64 bit times após HCRESET→0, connect e
   low-speed detect atualizam PORTSC bits 0 e 8.
3. **Global Reset — GRESET** (USBCMD bit 2, §2.1.1, p. 12): HC envia o reset
   global **no USB** e reseta toda a lógica, **inclusive os registradores
   internos do hub** (ao estado de power-on). **Software limpa o bit após
   mínimo de 10 ms** (Chapter 7 da USB Spec). Chip Hardware Reset equivale,
   menos o sinal no USB.
4. **Estado pós-reset das portas** (§2.1.7, p. 16): PORTSC volta a 0080h —
   sem device, porta disabled, linha SE0; transição para attached (se houver
   device) em até 64 bit times.
5. **SOFMOD é perdido no reset** (§2.1.6, p. 15): HC Reset ou Global Reset
   resetam SOFMOD ⇒ software deve manter cópia e reprogramar.
6. **Reprogramação básica antes de rodar de novo** (regras de cada registro):
   FLBASEADD com base 4-K aligned (§2.1.5, p. 15); FRNUM só word-write e só
   com HCHalted=1 (§2.1.4, p. 14); **CF** (USBCMD bit 6) como última ação da
   configuração — sem efeito hardware, semáforo de software (§2.1.1 bit 6,
   p. 11); então RS=1 (§3.4.1, p. 26: "HCD … causes the Host Controller to
   execute the schedule by setting the Run/Stop bit … to Run").
7. **Efeito de qualquer reset sobre command/status** (Table 7, §3.4.1.4,
   p. 30): após **HC Reset** ou **Global Reset**, todos os bits listados
   (Run/Stop, USB Int, USB Error Int, Resume received, Host System error, HC
   Process Error, HC halted, Config flag, Active, Babble, Stall) ficam **0**.
8. **Reset de porta** (PORTSC bit 9, §2.1.7, p. 16): porta desabilitada e
   envia reset signaling USB; software deve garantir a duração correta
   (USB Spec). Reset de porta também termina transferência e desabilita a
   porta imediatamente (§2.1, p. 11).
9. **Regras de ordenação ligadas a suspend/resume** (§2.1.1 bits 3−4, pp. 11−12;
   §2.1.7.1, p. 17): EGSM só com RS=0; FGR limpo após 20 ms, EGSM limpo junto
   ou depois de FGR=0; para terminar resume corretamente (SE0), bits de
   suspend/resume devem ir a 0 na mesma escrita (ou suspend depois de resume);
   em HC globalmente suspenso, limpar bits do HC antes dos bits da porta.

> Os passos 1→7 são a **síntese** das regras acima (a spec não dá um
> procedimento numerado único de "global reset"); cada passo cita a regra de
> onde saiu. O único procedimento numerado da spec na vizinhança é o de
> debug/single-step (§2.1.1.1, pp. 12−13), reproduzido no §2.1 deste REF.

---

## 8. Interrupts — resumo (§4, pp. 35−37 / PDF 41−43)

- Duas classes: **transaction-based** (mascaráveis via USBINTR; TDs podem ter
  IOC individual) e **non-transaction-based** (Resume Received §4.2.1, HC
  Process Error §4.2.2, Host System Error §4.2.3 — estas duas últimas **fatais:
  HC para e emite hardware interrupt imediato**).
- Em operation normal, interrupts são **adiados até a última transação do
  frame completar** (processamento em lote); o interrupt pode só ser sinalizado
  após o SOF do frame seguinte — isso garante que software pode processar até
  **Frame List Current Index − 1** com segurança (p. 35).
- Handler lê o status do HC como primeira ação; processamento pesado fica para
  DPC (§4, p. 35).
- §4.1.1 (p. 35): CRC/Timeout decrementa C_ERR do TD; C_ERR inicializado por
  HCD = **3** para todos os tipos exceto isócrono.

## 9. Legacy keyboard/mouse (§5, pp. 38−41)

A spec descreve suporte legacy SMI#-via-KBC (registrador **LEGSUP** no PCI
config space da function 2, §5.2.1, pp. 39−41; KBC access logic §5.2.2,
p. 41). Fora do escopo deste REF (UHCI "moderno" não depende disso), mas
existe na spec — registrado para completeness.

---

## Proveniência do PDF (ticket #5-E0)

**Documento:** Intel, "Universal Host Controller Interface (UHCI) Design
Guide", **Revision 1.1, March 1996** (order number 297650-002), 47 págs.,
PDF gerado da UHCI11D.DOC original (metadata: title "UHCI11D.DOC",
Microsoft Word → Acrobat PDFWriter 2.01, creation date 17/mai/1996).

**Arquivo local:** `docs/uhci/Intel-UHCI-Design-Guide-1.1.pdf`
- tamanho: 524.648 bytes (< 15 MB, ok para o repo)
- sha256: `ce6e77ffbb03e320a4407424d3f485a6cb450b20fde4185a6c67ef808ec223c2`
- verificação: `%PDF-1.1` nos primeiros bytes; `pdfinfo`: 47 páginas;
  título/página 1: "Universal Host Controller Interface (UHCI) Design Guide /
  REVISION 1.1 / March 1996".

**URLs (todas verificadas em 30/dez/2026):**
1. `https://intel-vintage-developer.eu5.org/DESIGN/USB/DESIGNEX/UHCI11D.PDF`
   — espelho da árvore original do site de desenvolvedores da Intel
   (developer.intel.com/design/USB); página-LitCentr correspondente:
   `https://intel-vintage-developer.eu5.org/DESIGN/LITCENTR/LITWEB/23AA6.HTM`
   (© 1997 Intel), que oferece **somente** uhci11d.pdf (524648 bytes).
2. `http://ftp.netbsd.org/pub/NetBSD/misc/blymn/uhci11d.pdf` (e espelhos
   `https://mirror.accum.se/mirror/netbsd.org/NetBSD/misc/blymn/uhci11d.pdf`,
   `https://mirrors.mit.edu/pub/NetBSD/misc/blymn/uhci11d.pdf`) — **byte-idêntico**
   ao item 1 (mesmo sha256). **Foi o arquivo usado.**
3. Cross-check: `https://web.archive.org/web/20100326195950/http://www.usbman.com/WebDrivers/usbpdffiles/UHCI%20Intel%20Specification.pdf`
   — mesma spec rev 1.1, mas re-saveado (sha256 diferente, `b47f6962…`); não usado.
4. URL original da Intel (morta): `http://developer.intel.com/design/USB/designex/uhci11d.htm`
   ( Wayback snapshot 1999; o .PDF correspondente já era 404 em 2000-03-01).
   `http://stuff.mit.edu/afs/sipb/contrib/doc/specs/protocol/usb/UHCI11D.PDF`
   (citado pela Wikipedia) — servidor atualmente inacessível daqui
   (connection reset), conteúdo idêntico aos mirrors acima.

**Por que "1.2" não foi encontrado (e por que 1.1 é a final):**
- A própria **Revision History** da spec (p. vi impr. / PDF 6) lista apenas:
  v1.0 novembro/1995 e v1.1 21/março/1996 — a tabela **termina em 1.1**.
- Página do Intel Literature Center (item 1, © 1997): só uhci11d.pdf.
- Lista de documentos do usb.org (developers/docs): "Universal Host
  Controller (UHCI) Design Guide, Revision 1.1; 47 pages; Mar. 1996".
- Referências externas (OSDev wiki, Wikipedia, HP/TCG/B&H photo, manuais de
  motherboards, patentes): **todas citam UHCI 1.1**.
- A citação de patente "UHCI … Revision 1.2, Sep. 25, 1998" que circula em
  resultados de busca (ex.: US7093118) é **de outro documento Intel**
  ("Instantly Available Power Managed Desktop PC Design Guide", rev 1.2);
  a citação UHCI daquele mesmo patente é rev 1.1 (verificado no PDF da patente).
- Busca por "UHCI12D"/"uhci 1.2" na web aberta e no índice do Wayback
  (CDX de developer.intel.com/design/USB): **zero resultados**.
- Conclusão: não há rastro público de uma UHCI Design Guide rev 1.2; a "1.2
  (1997/1999)" do ticket muito provavelmente é confusão com (a) o © 1997 da
  página LitCentr do espelho, (b) OHCI 1.0a (14/set/1999) ou (c) EHCI.
  **1.1 (mar/1996) é a revisão final publicada** — todos os drivers
  conhecidos (Linux uhci-hcd, FreeBSD uhci, QEMU hcd-uhci) implementam 1.1.
