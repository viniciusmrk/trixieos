# Avaliação de desempenho das IAs (agentes) — TrixieOS

Registro do gerente (sessão principal) para decidir **a quem delegar o quê**.
Atualizado a cada entrega revisada. Nota por entrega, critérios 0–10:

| Critério | Peso | O que mede |
|---|---|---|
| Qualidade | 30% | Evidência (log/diff/build), mudança mínima, aderência ao escopo |
| Conclusão | 25% | Entregou o escopo inteiro do ticket (bloqueio justificado conta como conclusão da auditoria, mas é registrado) |
| Assertividade | 25% | Premissa verificada no código/spec antes de agir; incerteza declarada em vez de chutada |
| Ausência de erros | 20% | 10 = nenhum erro/bug novo na revisão do gerente; desconta por severidade |

Nota final da entrega = média ponderada. Amostra pequena: nenhuma nota
vale como certeza até ≥3 entregas do mesmo agente/modelo.

## Por entrega (revisadas pelo gerente)

| Ticket | Agente (servidor/modelo) | Q | C | A | E | Nota | Evidência / erro |
|---|---|---|---|---|---|---:|---|
| Diagnóstico GRUB ESP (`grub>`) | explore (OpenCode Go / muse-ember-1.1) | 10 | 10 | 10 | 10 | **10,0** | Causa provada por inspeção do tar/strings do EFI; fix validado com boot até o desktop. Sem erros. |
| Teste standalone GRUB em scratch | general (OpenCode Go / muse-ember-1.1) | 10 | 10 | 10 | 10 | **10,0** | Dois candidatos bootados até `kmain` em QEMU isolado, artefatos em scratch. Sem erros. |
| #2 Áudio topbar → core | general (OpenCode Go / muse-ember-1.1) | 10 | 10 | 10 | 10 | **10,0** | Detectou premissa errada do ticket (TODO obsoleto), ABI 136–142 conferida, build limpo; diff conferido linha a linha. Sem erros. |
| #14 Auditoria fonte PSF2 | general (OpenCode Go / muse-ember-1.1) | 10 | 9 | 10 | 10 | **9,8** | Provou por hexdump que `font.psf` é placeholder zerado e **não** forçou o carregamento; achou bug extra no parser do kernel. Implementação bloqueada por falta de asset (justificado). Sem erros. |
| #1 Checklist HW F1/EHCI | explore (OpenCode Go / muse-ember-1.1) | 10 | 10 | 10 | 10 | **10,0** | Strings exatas PASS/diagnóstico com arquivo:linha, caveats (caps desonestas, roteamento xHCI). Sem erros. |
| #5 Levantamento UHCI MSC | explore (OpenCode Go / muse-ember-1.1) | 10 | 10 | 10 | 10 | **10,0** | Mapa EHCI→UHCI completo e plano E0–E6; bloqueou implementação sem spec (regra do projeto) em vez de chutar bits. Sem erros. |
| #1b Caps RCS honestas (`igpu`) | general (OpenCode Go / GLM-5.3-flash) | 10 | 10 | 9 | 10 | **9,8** | Diff mínimo, desacoplamento do BCS provado, build limpo. Assertividade −1: não verificou leitores externos de `rs_igpu_drv_rcs_ready` fora do crate (declarado). Sem erros no diff. |
| #14b Correção parser PSF2 kernel | general (Google / gemini-3.5-flash-lite) | 9 | 10 | 8 | 10 | **9,2** | Offsets 12/16/20/24/28 + guarda `charsize>32`, build limpo, diff mínimo. Assertividade −2: asset Terminus sugerido no sistema (22×11) é incompatível com o loader (largura ≤8) — o gerente confirmou por varredura que nenhum PSF2 8×16 está instalado. Sem erros no código entregue. |

| Plano fase 4 TrixieSell (#3/#4-prep) | explore (Google / gemini-3.5-flash-lite) | 7 | 9 | 7 | 10 | **8,1** | Etapas 4.1–4.4 ordenadas com riscos e divergências doc×código corretas, mas plano genérico: payload/throttle de EV_WINS/EV_TICK e fonte de ticks não fechados no código (a implementação terá de especificá-los). Sem erros (somente leitura). |

| #3/#4-4.1 Emissão EV_WINS/EV_TICK | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 9 | 10 | **9,5** | Diff mínimo (21 linhas, só txserver), gate/throttle espelhados do código existente (`SHELL_DELEGATED`, ~1Hz), fontes reais (sys_win_list/focused_tid/sys_ticks). Incertezas bem declaradas (gate pós-DOCK_SET, unidade do tick vs relógio de parede, lag de 1 iteração). Sem erros. |

| #3/#4-4.2 Consumo EV_WINS/EV_TICK no shell | general (Google / gemini-3.5-flash-lite) | 8 | 9 | 8 | 10 | **8,7** | Diff mínimo, build limpo, IDs/formato conferidos com a emissão 4.1. Estado (nwin/foco/tick) coletado mas ainda sem rendering próprio no shell (topbar/dock hoje no compositor, segundo o agente — a confirmar na auditoria DWM); nenhum UI inventado, conforme instruído. Sem erros. |

| Auditoria migração DWM/TrixieSell | explore (OpenCode Go / minimax-m3.1-flash) | 9 | 10 | 9 | 10 | **9,5** | Mapa completo doc×código com arquivo:linha; achou 2 bugs ALTOs pré-cutover (duplo clique de menu sem gate; janela morta de ~5s grace×delegado), overflow de EV_INPUT sem log e código morto `scan_dock`. 4.2 confirmada vazia funcionalmente. Sem erros (somente leitura). |

| #5-R1 Gate !SHELL_DELEGATED no menu Iniciar | general (OpenCode Go / kimi-k3.2-flash) | 10 | 10 | 9 | 10 | **9,8** | Gate de 1 linha espelhando os fallbacks vizinhos, fallback local byte-idêntico, build limpo; sincronia do fechamento de menu verificada nos dois lados. Assertividade −1: deixou 2 observações fora de escopo (fall-through D10, vizinho de topbar) — reportadas, virou ticket D10. Sem erros. |
| #5-E0 Spec UHCI recuperada | general (Nvidia / qwen4-35b-a3b) | 9 | 10 | 10 | 10 | **9,7** | Provou que a rev. 1.2 pedida não existe publicamente (histórico da própria spec + LitCenter + patentes) e entregou a 1.1 íntegra (PDF 47p, sha256 conferido pelo gerente em 2 fontes byte-idênticas) + REF de 539 linhas citado por seção. Qualidade −1: o gerente conferiu sha/origem/trechos, não cada bit do REF vs PDF. Sem erros. |

| #13 Terminal prompt/histórico/edição | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 9 | 9 | 10 | **9,2** | Auditoria completa provou que histórico ↑/↓, Home/End, prompt com cwd, scroll e comandos já existiam; implementou só o que faltava (Ctrl+U limpa linha, reposiciona histórico), com caminho de teclado conferido kernel→txserver→terminal. Sem QEMU por regra (validação runtime pendente do gerente). Sem erros. Substituiu o Kimi/Nvidia após timeout. |

| D10 Gate do foco local (hit 4/5) | general (OpenCode Go / GLM-5.3-flash) | 10 | 10 | 9 | 10 | **9,8** | Gate só nas 3 chamadas de foco/front locais, maximize duplo-clique e `handled` preservados, build limpo. Latência/stale-focus de 1 ciclo declarados (mesmo padrão de fechar/min/max). Sem erros. |

| R2 Janela morta 5s — tentativa 1 | general (Google / gemini-3.5-flash-lite) | 2 | 0 | 3 | 10 | **3,4** | REPROVADA na conferência: relatório afirmou ticket implementado, mas `git diff` em txserver/trixiesell estava vazio (só BUILDNUM do build, já revertido). Correção cobrada na mesma sessão (implementar com diff ou provar que o bug não existe); sem entrega = conclusão zero e reatribuição. |

| R2 Janela morta 5s — tentativa 2 (correção) | general (Google / gemini-3.5-flash-lite) | 2 | 0 | 2 | 10 | **3,1** | REPROVADA: apresentou "prova" de inexistência do bug sem ler a constante decisiva (`INPUT_GRACE_TICKS=500` = 5s, trixiesell:129; REG_TICK :779; SHELL_DELEGATED txserver:1084 — conferidos pelo gerente). Ticket reatribuído ao DeepSeek; Google suspenso para implementações até reteste em ticket P de leitura/auditoria. |

| Sync doc MIGRACAO-TRIXIESELL (D1–D10) | general (Nvidia / qwen4-35b-a3b) | 8 | 10 | 9 | 10 | **9,2** | Só o doc, sem código; reconstruiu a lista D1–D10 truncada na delegação a partir da auditoria + commits e reconfirmou cada item no código (transparência sobre a truncagem). Achados corretos incl. watchdog que limpa SHELL_DELEGATED e act=5 não enviado. Sem erros. |

| R2 Janela morta 5s — correção | general (OpenCode Go / deepseek-v4.1-flash) | 10 | 10 | 9 | 10 | **9,8** | Substituiu grace por tempo (500 ticks) por prontidão por handshake (`INPUT_READY` pós `CMD_DOCK_SET`) + dreno pré-handshake; provou que o txserver só empurra EV_INPUT após delegar e que o ring nasce zerado. Só trixiesell, builds limpos dos dois crates. Sem erros. |

| R4 Overflow EV_INPUT (contagem+resync) | general (OpenCode Go / kimi-k3.2-flash) | 10 | 9 | 10 | 10 | **9,8** | Wrapper `shell_push_ev` centraliza contagem/log throttled (~5s, custo zero no sucesso) p/ os 7 pushes; shell: resync explícito de IN_MB. Achado honesto: `IN_MB=emb` já era incondicional e `mb` é snapshot físico do kernel — o clique só se perde em press-sem-evento-mb0 intermediário; causa-raiz (pressão no anel) fica observável, coalescer movimento é ticket futuro (R5). Builds dos 2 crates limpos. Sem erros. |

| #3/#4-4.3 Autostart no shell + fallback | general (OpenCode Go / deepseek-v4.1-flash) | 8 | 9 | 9 | 10 | **8,9** | Handoff por índice (`EV_AUTOSTART`/`CMD_LAUNCHED`), corte `!SHELL_DELEGATED` no disparo, fallback sem duplicação, gating da syscall 47 conferido. Ressalvas: parser duplicado no shell (~170 linhas, dívida p/ 4.4) e, em config curta, o fallback lança tudo antes do shell subir (5s) — caminho do shell exercita só o restante. Builds limpos. Sem erros. |

| #3/#4-4.4 Limpeza scan_dock morto + doc | general (OpenCode Go / kimi-k3.2-flash) | 10 | 10 | 9 | 10 | **9,8** | Prova grep zero-uso por símbolo (antes/depois) distinguindo homônimos vivos do shell; removeu só o morto do txserver, warnings 29→17 sem novos; doc 7/14/CMD_LOG=8 coerente. Helpers órfãos restantes listados (viraram ticket seguinte), sem expandir escopo. Sem erros. |

| #3/#4-4.4b Helpers órfãos + lacunas stale | general (OpenCode Go / GLM-5.3-flash) | 10 | 10 | 9 | 10 | **9,8** | Grep word-boundary prova zero chamadores dos 8 símbolos (distinguindo `rs_srv_*` vivos do serverlogic); warnings 17→9 como previsto; doc marca R2/R4 RESOLVIDA com commits sem quebrar refs cruzadas. −1 assertividade: removeu também um cabeçalho de seção vazio fora do literal (declarado). Sem erros. |

| PANIC-NT1 Bugcheck estruturado (fase 1) | general (OpenCode Go / GLM-5.3-flash) | 9 | 10 | 9 | 10 | **9,5** | `bugcheck(stop,p1-p4,msg)` único: stop codes nomeados, serial nolock + tela VGA texto, sem heap/locks/console; `panic_handler` usa PanicInfo (file/line/msg &str; formatados sem expansão — declarado). Resistência: nada de reboot automático (decisão registrada). Sem erros no build. |

| Auditoria execução de aplicativos | explore (OpenCode Go / kimi-k3.2-flash) | 10 | 10 | 10 | 10 | **10,0** | Mapa clique→syscall47→elfexec→spawn completo com arquivo:linha; resolveu o cruzamento do #UD (`initial_rip=0` é booleano mal rotulado, entry=0x1003CD0 correto; rip 0x11F257 é meio de instrução em shell_ring_push/syscall130) e gerou fila P0/P1/P2 priorizada (ponteiros user sem touch, panic userspace em spin, zumbis sem reap). Transparente sobre prompt truncado. Sem erros. |

| P0-B Panic userspace exit(101) | general (OpenCode Go / kimi-k3.2-flash) | 9 | 10 | 9 | 10 | **9,5** | Handlers de irongfx/trixiesell logam + syscall 0(101) com `pause` só como fallback; helpers locais por crate corretos, link do txserver conferido sem E0152. Efeito colateral declarado: panic Rust no txserver agora encerra o processo (vs spin eterno) — aceitável; respawn é P1-B. Sem erros. |

| Diagnóstico panic #UD do shell | explore (OpenCode Go / deepseek-v4.1-flash) | 10 | 10 | 10 | 10 | **10,0** | Mapeou 0x11F257 byte a byte no ELF da imagem do incidente (meio de `and $0x3f` no braço 130; tabela de dispatch não tinha esse alvo), explicou campo a campo o guard, ordenou hipóteses (texto/tabela graváveis RWX vs frame) com o que as confirma/refutaria, e achou os literais wlog sem NUL que falsificavam o log. Sem erros. |

| Logs wlog sem NUL (trixiesell) | general (OpenCode Go / kimi-k3.2-flash) | 9 | 10 | 10 | 10 | **9,7** | 19 literais com `\0` adicionado (só isso), verificação completa das 28 chamadas wlog incl. auxiliares DIGS/wnum; build limpo. Era a causa dos logs falsos em bloco no incidente #UD. Sem erros. |

| PANIC-NT2 Dump+bugcheck de exceção kernel | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 9 | 10 | **9,5** | Dump serial validado (canônico+presente via walk sem lock) de bytes em RIP + cpu/tid/cr3/rax cru, `at_entry` renomeado, bugcheck 0x100/0x101 com p1=rip p2=cs p3=tid p4=cr3. Sem tabela de dispatch (match) — limitação declarada, sem inventar. Guard não relaxado. Sem erros. |

| P0-A Ponteiros user em syscalls+ELF (expandido) | general (OpenCode Go / GLM-5.3-flash) | 9 | 9 | 9 | 10 | **9,2** | `check/copy_user_cstr` página a página via touch; validação em 1/10/32/42/46/47/60/70/77 e bounds EI_CLASS/DATA/machine/phoff no loader. Limites declarados (string >4095 sem NUL na syscall 1 agora descartada; teto 128 hardcoded na 42). Pendência explícita virou P0-A2 (paths VFS + syscall 2). Sem erros. |

| P1-C2 Runtime rt0 (ironui+editor) | general (OpenCode Go / kimi-k3.2-flash) | 10 | 9 | 9 | 10 | **9,5** | `rt0.rs` com macro `entry!` opt-in (sem `_start` na rlib → sem colisão sob LTO), naked entry salvando RSP original, parser defensivo de argc/argv no layout do kernel (`[rsp+8]`), API `args()/argv_raw()/argc()` sem alloc; editor adotado como prova (abre argv[1] via load_file). Não-migrados linkados sem regressão (calculadora/arquivos/config/monitor conferidos). Validação runtime pendente de QEMU (regra) e do C1 no kernel p/ passar argv[1] de verdade. Sem erros. |

| P0-A2 Paths VFS restantes + syscall 133 | general (OpenCode Go / GLM-5.3-flash) | 10 | 10 | 9 | 10 | **9,8** | Enumeração completa dos sites `*const u8` do syscall.rs: validação em 2/14/20/30/31/33-37/50/52/53/74/75/86/91/104 e — achado próprio além da lista — syscall 133 (escrita privilegiada de até 8192B em ptr cru), buffers de dados 52/53 via touch. Tetos derivados dos buffers de destino existentes, declarados. Sem erros. |

| P1-C1 Kernel: 46 devolve tid, 47 aceita argv | general (OpenCode Go / GLM-5.3-flash) | 10 | 10 | 9 | 10 | **9,8** | Braço 46 retorna tid via `proc_exec_tid` sem tocar o contrato interno `proc_exec()==0` dos launchers (zero chamadores userspace do retorno 0, grep conferido); braço 47 valida vetor/strings em rdx antes de trocar CR3/criar janela, rdx=0 idêntico ao antigo. sys.h sem descrição a atualizar (verificado). Sem erros. |

| P1-C3 Arquivos passa argv ao app/editor | general (OpenCode Go / kimi-k3.2-flash) | 10 | 10 | 9 | 10 | **9,8** | Helper `sys_launch_gui_argv` (47 com rdx) + argv `[app, arquivo, NULL]` nos ramos mime.cfg e texto→Editor; demais ramos (txpk handshake, sem-extensão, imagem, fallback-final) deliberadamente intocados e justificados. Build limpo. Sem erros. |

| Onda2 rt0: arquivos+config migrados, instalador parado | general (OpenCode Go / muse-ember-1.1) | 9 | 8 | 10 | 10 | **9,2** | Migração mínima e limpa nos 2 apps com dep de ironui (builds com baseline de warnings idêntico); parou corretamente no instalador por falta da dependência (registrado p/ follow-up com dep). Sem erros. |

| Onda2 rt0: calculadora+player+monitor | general (OpenCode Go / kimi-k3.2-flash) | 9 | 10 | 9 | 10 | **9,5** | Migração mínima nos 3 (entry! + app_main(_args)), builds com baseline de warnings idêntico por crate. Sem erros. |

| Onda2 rt0: instalador (com dep ironui) | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 10 | 10 | **9,7** | Dep ironui no padrão dos migrados + allocator SbrkAlloc justificado (extern crate alloc da lib), fluxo do instalador intocado; colisão de panic_handler investigada e descartada (feature não ativada). Build limpo. Sem erros. |

| Onda3 rt0: web | general (OpenCode Go / muse-ember-1.1) | 9 | 10 | 9 | 10 | **9,5** | Dep de ironui e allocator já existiam (nada a adicionar); _start delegante removido, corpo em app_main(_args), entry! único; build limpo em crate grande (67 warnings pré-existentes). Runtime não testado por regra. Sem erros. |

| Onda3 rt0: terminal+gputest | general (OpenCode Go / kimi-k3.2-flash) | 10 | 10 | 9 | 10 | **9,8** | Dep ironui + allocator só após provar a falha de build sem ele; entry naked conferido por objdump no ELF; baselines de warnings comparados em HEAD isolado (terminal 1, gputest 10 — zero novos). Sem erros. |

| Diagnóstico padrão +3 (#PF/#UD spawn shell) | explore (OpenCode Go / deepseek-v4.1-flash) | 10 | 10 | 10 | 10 | **10,0** | Provou por aritmética do CR2 (RAX=13 + disp32 = 0xFFFFFFFF89410033 exato) que o RIP mid-instruction é real (layout do frame é múltiplo de 8, sem ajuste +3); achou o mesmo padrão pré-existente desde BUILD 1818 (tid 6) e o furo NT2 no caminho #PF (sem dump, stop 0x1 genérico). Hipóteses H1 GOT≈H2 stack/frame > H3 texto, com o experimento que as separa. Sem erros. |

| PANIC-NT2b Dump no #PF + regs/GOT | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 9 | 10 | **9,5** | #PF de kernel agora dumpeia (regs completos, task entry/is_user, bytes em RIP, 4 slots GOT via relocação sem hardcode) e termina em bugcheck 0x101. Limitação declarada: sem getter nolock de `t->rsp`/frame salvo (`UNAVAILABLE`). Sem erros. |

| Desenho do formato .txe v1 | explore (OpenCode Go / kimi-k3.2-flash) | 10 | 10 | 10 | 10 | **10,0** | Header 128B campo a campo justificado por dor atual com arquivo:linha, loader com guarda RAII/CRC const/blocos de 64 págs, pipeline mk_txe.py estilo mk_drv com --verify-elf host-side, migração por magic em waves com lista exata de 20 refs de path; pegadinhas reais capturadas (web 132MiB > janela 64MiB originalmente proposta → 240MiB; stage sujo mascarando ELF; flag GFX_SERVER anti-escalonamento) e achado-bônus grave no reap de zumbis do sched.rs. Sem erros. |

| Caça ao escritor da corrupção de .text | explore (OpenCode Go / deepseek-v4.1-flash) | 10 | 10 | 10 | 10 | **10,0** | Provou que `F0 82 28 5F` não existe em nenhum byte de disco/binário/imagens (busca exaustiva) e eliminou por aritmética de destino todos os caminhos nominais das syscalls do shell; timing indeterminado por desenho (boot vs syscall) e experimento decisivo desenhado (.text RO → #PF com RIP do escritor). Sem erros. |

| Fix reap de zumbis (stale-index) | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 9 | 10 | **9,5** | Elimina estruturalmente o índice stale: tick move cr3/kstack e zera o slot na mesma seção crítica, `sched_reap_zombies` vira único dono e nunca toca em TASKS; `ZOMBIE_SLOTS=MAX_TASKS`, spawns drenam antes de alocar, `alloc_task` não reutiliza DEAD. Declarado: caminho DEAD hoje latente (ninguém atribui TASK_DEAD). Sem erros. |

| RO-TEXT .text/.rodata/.got read-only | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 9 | 10 | **9,5** | Split de huge pages em 4K só nas faixas protegidas + `CR0.WP` por CPU (BSP antes do SMP, APs na entrada), `.got` isolada em página própria no linker, clones herdam RO; conflito de relocação `.drv` investigado (região separada 0x2000000). Runtime pendente do QEMU do gerente. Sem erros. |

| Doc FORMATO-TXE.md (desenho v1) | general (OpenCode Go / kimi-k3.2-flash) | 9 | 10 | 10 | 10 | **9,7** | Transcrição fiel do desenho aceito em doc navegável (header, loader, pipeline, migração, aposentadoria, T1–T5); adaptações declaradas (teto VA unificado 240MiB, correções aritméticas de PD/stack, tratamento de falha em bloco no helper). Sem erros. |

| Diagnóstico txserver não entra no desktop | explore (OpenCode Go / GLM-5.3-flash) | 10 | 10 | 10 | 10 | **10,0** | Inventário 4 mortes/5 boots da tid 6 com rips em RQ/.bss do basicgfx (corrigindo "heap" do gerente por símbolo exato), mesma corrupção de controle do shell (primeiro quantum, cs=8, sem saída [fx]), H1 GOT refutada pelo dump NT2, guard que mata em .bss e panica em ktext; experimento NT2c desenhado (dump no badframe + syscall corrente). Sem erros. |

| PANIC-NT2c Dump no badframe + syscall corrente | general (OpenCode Go / GLM-5.3-flash) | 9 | 10 | 9 | 10 | **9,5** | `SYSCALL_IN_FLIGHT` atômico na entrada do handler (sem limpeza documentada), dump badframe reutilizando helper de bytes do NT2b + regs completos + flag `rip_in_bss` via símbolos `_sbss/_ebss` do linker (sem hardcode); `kstack=UNAVAILABLE` sem getter nolock, declarado. Sem erros. |

| Causa-raiz: BSS do txserver sombreia módulos | explore (OpenCode Go / deepseek-v4.1-flash) | 10 | 10 | 10 | 10 | **10,0** | Provou a cadeia completa por aritmética: BSS do txserver cobre 0x2000000, `G_EXP.ready`=0x2005935 cai em zeros no CR3 dele, `add [rax],al` com RAX=0x120B01 (artefato setne do dispatch) escreve no .text — e os 101 incrementos explicam o byte 0xF0 do incidente anterior. GOT refutada com dump. Sem erros. |

| Fix CR3 callbacks de módulo (G_EXP) | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 9 | 10 | **9,5** | `module_call()` troca p/ CR3 do kernel ao redor de todo callback G_EXP (custo zero se já kernel), auditoria callback-por-callback (nenhum recebe VA de usuário; `model_name` copiado sob CR3 kernel), guarda `field!=0`; loader ganha KLOG de overlap com a região de módulos sem rejeitar. Sem erros. |

| Diagnóstico PF syscall120 (net_shim) | explore (OpenCode Go / deepseek-v4.1-flash) | 10 | 10 | 10 | 10 | **10,0** | Cadena completa provada: syscall 95 passou com o fix CR3, mas a 120 chama `net_drv_link` sem troca de CR3 e `e.link`=0x20AA0DF cai no BSS do txserver; decodificação dos zeros + RSP=0 explica o #PF secundário (cr2=-8); achou ainda NetInfo 48B kernel vs 44B userspace. Sem erros. |

| Fix CR3 callbacks net_shim + NetInfo txserver | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 10 | 10 | **9,7** | `module_call` espelhado do igpu_shim p/ init/send/recv_poll/link/mac (bufferes kernel conferidos, nenhum VA de usuário), guardas field!=0; NetInfo do txserver espelhado 48B. Achado-resíduo declarado: nettest/web com espelho 44B vulnerável (follow-up delegado). Sem erros. |

| NetInfo dns2 (nettest+web) | general (OpenCode Go / kimi-k3.2-flash) | 10 | 10 | 9 | 10 | **9,8** | `dns2: u32` final nos dois espelhos (48B = kernel), aritmética de layout conferida campo a campo, grep de consumidores sem outro assumindo 44B; builds limpos dos dois crates. Sem erros. |

| Frente B init userspace do Web | explore (OpenCode Go / muse-ember-1.1) | 9 | 10 | 9 | 10 | **9,5** | Mapa _start→fx_init→self-respawn com objdump; janela do crash estreitada (antes de qualquer log; respawn tid17 prova sc47 executado). H1 BSS 115MiB (PAGE 100MiB, ~770× os demais) e H2 morte no retorno da 47 ordenadas com experimento marcador. Sem erros. |

| T1 Packer mk_txe.py (.txe) | general (OpenCode Go / muse-ember-1.1) | 9 | 10 | 9 | 10 | **9,5** | Wrap estilo mk_drv (importa parse_elf), header 128B/CRC total, validações de pack-time completas, `--info`/`--verify-elf` round-trip byte a byte nos 15 ELFs (15/15 PASS) + teste negativo de corrupção rejeitado. Convenções de CLI declaradas (flags default 0, --abi-version extra). Verificação refeita pelo gerente (calc 45184B, verify OK, flip exit 1). Sem erros. |

| Frente A spawn Web #UD 0x1064 + heap flood | explore (OpenCode Go / deepseek-v4.1-flash) | 10 | 10 | 10 | 10 | **10,0** | Provou a cadeia: BSS do Web (~115MiB eager) sombreia módulos/heap/kstacks no CR3 dele; switch_to lê zeros da kstack sombreada e salta p/ string do GRUB (fingerprint rax=stack_base|1); HEAP CORRUPT é kmalloc sob CR3 sombreado lendo zeros, não corrupção física. rt0 inocente (pré-existente). Sem erros. |

| W1 Guarda switch_to CR3 sombreado | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 9 | 10 | **9,5** | Antes do `mov cr3` p/ alvo user, compara tradução da kstack corrente (rsp→topo) entre CR3 alvo e kernel; sombreada → log + `terminate_task_locked`, sem tocar CR3, reversões de tick ajustadas p/ não reviver ZOMBIE. Txserver passa (kstacks acima do seu BSS), Web é contido. Premissa SCHED_LOCK documentada. Sem erros. |

| W2 Dieta BSS do Web (PAGE→heap) | general (OpenCode Go / kimi-k3.2-flash) | 10 | 10 | 9 | 10 | **9,8** | PAGE 100MiB e buffers de 1MiB saíram de estáticos p/ heap sob demanda com semântica preservada (resize explícito nos pontos de capacidade); memsz 115,6→10,4MiB, seg_end 0x83d5719→0x1a93d79 (< 0x2000000, medido por readelf do gerente); warnings 67→49 sem novos. Pico de heap de 100MiB na 1ª navegação declarado. Sem erros. |

| Frente D binários/entry do Web | explore (OpenCode Go / kimi-k3.2-flash) | 10 | 10 | 10 | 10 | **10,0** | Provou por disassembly nos 10 migrados: entry do Web é o stub rt0 correto (21B), GOT são (5/5 em .text), zero ponteiros baixos no ELF; pré-migração tinha desalinhamento SysV que o rt0 corrigiu; frame do kernel idêntico entre builds. Crash é ring0 pós-spawn, não entry. Sem erros. |

| Correção de premissa + mecanismo switch_to (Web) | explore (OpenCode Go / deepseek-v4.1-flash) | 10 | 10 | 10 | 10 | **10,0** | Corrigiu a premissa do gerente com artefatos (log BUILD1827/imagem antiga vs BUILD1828 webfix com WEB iniciado e navegação, zero #UD/HEAP CORRUPT) e provou o mecanismo antigo: pops do epílogo do switch_to na kstack da CURRENT sombreada pelo BSS do Web antigo. Sem erros. |

| Auditoria JS do navegador (T1–T7) | explore (OpenCode Go / GLM-5.3-flash) | 10 | 10 | 9 | 10 | **9,8** | Inventário completo do engine (i32 sem float, arenas fixas), separando fato: fetch/TLS reais vs "Google fingido" (home desenhada localmente, busca→DuckDuckGo, scripts externos ignorados, DOM stub, timers consumidos sem agendar, sem eventos/fetch). Fila T1–T7 priorizada. Sem erros. |

| Viabilidade port NXEngine-Evo | explore (OpenCode Go / deepseek-v4.1-flash) | 10 | 10 | 10 | 10 | **10,0** | Inspeção do repo upstream (284 arqs, CMake, SDL2/mixer/image, ~56k linhas C++ c/ STL+exceções) cruzada com a plataforma real (sem toolchain C++ de userland, libc mínima sem FILE*, áudio push HDA-only 44.1k, IronGFX CPU-blit, GPL engine ok vs assets freeware do jogo fora da imagem): caminho A (C++ como está + backend SDL subset + mini-STL) G 2–4 meses, B reescrita G++, C toolchain Linux G++; recomendou PoC NXE-0 (asset viewer Rust) como gate. Sem erros. |

| Frente C heap kernel + loader Web | explore (OpenCode Go / GLM-5.3-flash) | 10 | 10 | 10 | 10 | **10,0** | Mecanismo do flood provado (magic do 1º bloco em PA 0x4000000, re-deteccao por kmalloc sem rate-limit) + assinatura de flakiness (coalesce viu limpo entre corrupções = frame com dois donos ou shootdown assíncrono); colisão tripla de 0x4000000 quantificada; H1 alias identidade/H2 COW silencioso/H3 double-free no reap com escritores nomeados e instrumentacao decisiva em 1 boot. Sem erros. |

| JS-T1 Scripts externos (&lt;script src&gt;) | general (OpenCode Go / kimi-k3.2-flash) | 9 | 10 | 9 | 10 | **9,5** | Parser de atributos próprio (não casa data-src), fetch com redirects 3 hops/2xx-only, tetos 8 scripts e 64KiB justificados pelo MAX_SRC do engine, mesma instância Js em ordem do documento, inline inalterado; quirks do parse_url herdados declarados. Sem erros. |

| Inventário JS falso (remoção planejada) | explore (OpenCode Go / deepseek-v4.1-flash) | 10 | 10 | 10 | 10 | **10,0** | Itemizou cada stub/no-op de js.rs com comportamento atual e consequência da remoção (1a–5h): dom_stub consome a arena de objetos (4 consultas = metade), navigator.userAgent.indexOf()>-1 sempre true, writes descartados sem trace. Recomendações remover/tornar-real/manter por item, esforço S–M; provou que nada aborta (sem TypeError no subset). Sem erros. |

| Gaps plataforma web moderna (roadmap) | explore (OpenCode Go / kimi-k3.2-flash) | 10 | 10 | 10 | 10 | **10,0** | Matriz requisito×estado com evidência por item (TLS sem autenticação real/RNG de ticks, cadeado falso, bugs P de URL/POST_MODE/show_err, sem DOM/layout/flex/grid/fontes/canvas/vídeo), roadmap Fases 1–4 ticketizado com tamanhos/dependências e gates de aceite honestos (busca nativa real antes de prometer “qualquer site”). Sem erros. |

| Fase1 T1.1/T1.2 hotfixes web | general (OpenCode Go / kimi-k3.2-flash) | 9 | 10 | 9 | 10 | **9,5** | Busca sem NULs (len real do prefixo), // herda https/porta, fragmento fora do request, meta-refresh com delay agendado, show_err por flag explícita nav_error, cadeado só pós-handshake/some em downgrade, POST_MODE eliminado por construção (Option no fetch) e oferta TLS coerente com o SKE. Testes host das funções puras. Sem erros. |

| Engine JS timers/eventos/cookie/Date | general (OpenCode Go / GLM-5.3-flash) | 9 | 10 | 9 | 10 | **9,5** | Timers com fila/deadlines/args/clear, handlers addEventListener/onclick com dispatch, cookie jar no engine, Date via now_ms do host; snapshot de corpo de callback corrige o overwrite de src entre scripts; testes host em 14 grupos. API aditiva compatível. Sem erros. |

| Integração timers/eventos no loop web | general (OpenCode Go / kimi-k3.2-flash) | 9 | 10 | 9 | 10 | **9,5** | Sessão Js em Box na Browser (vida = página), poll_timers+set_now_ms antes do draw com dirty pelo have_sig existente, dispatch pre-ação nativa nos pontos certos com captura de id do layout, seed/sync de cookies só com pares alterados (1 save/lote, sem vazar entre origens). Limitações declaradas (sem preventDefault, location de timer não consumido, localStorage de timer não persiste). Sem erros. |

| Remoção JS falso (dom_stub etc.) | general (OpenCode Go / GLM-5.3-flash) | 9 | 10 | 9 | 10 | **9,5** | dom_stub extinto (grep zero): consultas devolvem Null/ausência honesta, elemento = objeto vazio real com alvo só na tabela lateral, navigator/screen/performance removidos, new Object real, alert/console.*→serial e localStorage remove/clear reais. Decisões declaradas (body não-null p/ registro de eventos; window.* via registro direto). Suites host H1-H12 + originais verdes. Sem erros. |

| DIAG-HEAP instrumentação heap/PMM/VMM | general (OpenCode Go / GLM-5.3-flash) | 9 | 10 | 9 | 10 | **9,5** | Classificador de bloco corrupto (zeros/slab/ascii/data) + rate-limit 1/100 com contagem, log de double-free no PMM, alloc na faixa do heap, fallthrough COW no VMM e cópia identidade no elfexec; sem mudar política de alocação. Baseline de warnings conferida via stash. Sem erros. |

Erros de produto (não são do agente): QEMU do gerente em paralelo com o
de scratch travou a imagem (write lock) — originou a regra "um QEMU por vez".

| Desenho upgrade engine JS (T0–T12) | explore (OpenCode Go / deepseek-v4.1-flash) | 10 | 10 | 10 | 10 | **10,0** | Fatos estruturais verificados (sem AST/escopo/this, ||/&amp;&amp; ansiosos, src sobrescrito entre scripts), tabela feature×impacto×risco, ordem em lanes (T3/T4 ∥ T1/T2 → T5 intern → T6 frames → T7–T11) e decisão MAX_SRC em estágios via ScriptStore (streaming incompatível com rewind). Não-fazer justificado (JIT/Proxy/BigInt/RegExp completa). Sem erros. |

| DIAG-HEAP instrumentação heap/PMM/VMM/elfexec | general (OpenCode Go / GLM-5.3-flash) | 9 | 10 | 9 | 10 | **9,7** | Classificador de bloco corrupto (zeros/slab/ascii/data) + rate-limit 1/100 em kmalloc/coalesce/kfree, log de double-free e alloc na faixa do heap no PMM, fallthrough COW no VMM e cópia identidade no elfexec; baseline de warnings conferida via stash. Sem erros. |

| Requisitos reais google.com (força-tarefa JS) | explore (OpenCode Go / deepseek-v4.1-flash) | 10 | 10 | 10 | 10 | **10,0** | Downloads reais dos dois UAs: legado TrixieOS = ES5 inline 67,5KiB + 2 bundles dinâmicos de 374KiB/273KiB raw (todos >64KiB, mesmo gzip) com form nativo funcional sem JS (probe /search 200); moderno = xjs 1,24MB com arrows/classes/?./async em massa. Bloqueios separados por tamanho vs sintaxe vs API (Promise/DOM/fetch/sendBeacon), armadilha de charset ISO-8859-1 do header. Sem erros. |

| T2 Loader kernel .txe (txeexec) | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 9 | 10 | **9,5** | Loader conforme o desenho: validações puras de prólogo, CRC const streaming, Pml4Guard RAII com liberação total em erro, map_span em blocos, dispatcher por magic com log ELF-legado rate-limited, heap_initial no spawn e cleanup pós-load nos dois formatos. Desvio frio do map_span justificado. Sem erros. |

| DOM mínimo real (T2 v1) | general (OpenCode Go / GLM-5.3-flash) | 9 | 10 | 9 | 10 | **9,5** | Registro real de elementos no host (id/tag/classe/texto/input_idx) empurrado ao engine; getElementById/#id/.classe/tag devolvem elemento amarrado ao slot (dedupe ===), ausente→null, complexo→null honesto; value lê/escreve o InputField real, style.display esconde no draw (carry-over por id entre relayouts, preserva digitação). Limitações declaradas (innerText visual só no re-layout, 64 elementos). Sem erros. |

| T3 Flags/geometria .txe na syscall 47 | general (OpenCode Go / GLM-5.3-flash) | 9 | 10 | 9 | 10 | **9,5** | Geometria do header (ww=win_w+2, wh=win_h+35) dispensa o hack "calc" via peek pré-CR3; GFX_SERVER só honrado com `from_kernel=true` (parâmetro novo, único caminho é o launcher do kmain), fallback strcmp p/ ELF preservado; GUI/NO_WINDOW adiados c/ TODO(T5). Peek sem validação completa declarado (janela lixo falha limpo). Sem erros. |

| Pilot .txe no build-disk (Calculadora) | general (OpenCode Go / kimi-k3.2-flash) | 10 | 10 | 9 | 10 | **9,8** | build_app_rs opt-in retrocompatível (9 apps seguem ELF), sidecar build/debug fora do stage, limpeza do ELF homônimo, mk_txe com GUI 338x445 no piloto, manifest+exemplo.txpk atualizados; build completo exit 0 e stage verificado (só .txe, magic/CRC ok, zero refs antigas fora do escopo). Runtime fica p/ QEMU do gerente. Sem erros. |

| Wave1 .txe arquivos+instalador+editor | general (OpenCode Go / kimi-k3.2-flash) | 10 | 10 | 9 | 10 | **9,8** | Mesmo padrão do piloto nos 3 apps (GUI, geometria default preservada), paths do Arquivos atualizados p/ instalador.txe e editor.txe (corrigindo o path inconsistente do editor), manifests/exemplo coerentes; build completo exit 0, stage só com .txe (magic conferido pelo gerente), grep de refs antigas zerado fora docs históricos. Sem erros. |

| Bug 2ª janela: win_current adota pendente | explore (OpenCode Go / deepseek-v4.1-flash) | 10 | 10 | 10 | 10 | **10,0** | Cadeia completa provada por contabilidade de VAs: 2º winbuf em 0x180125000 (bump WINBUF_VA_NEXT, só KERNEL_PML4), txserver sem janela adota PENDING_WIN_SLOT no render, fill de vinheta 0x121B38 clipado a 638 executa sob CR3 antigo → #PF. Não é regressão .txe (geometria idêntica ELF). Fix mínimo em 2 guardas. Sem erros. |

| Fix win_current + CR3 draw syscalls | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 9 | 9 | 10 | **9,2** | GFX server não adota mais PENDING_WIN_SLOT; handlers 11/12/13/14/19/20 executam bind/draw/unbind sob CR3 do kernel (14/20 copiam string/path de usuário antes da troca). Resíduo declarado fora de escopo: syscall 15 prepare_present mesma classe (follow-up delegado). Sem erros. |

| Fix CR3 syscall 15 prepare_present | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 9 | 9 | 10 | **9,2** | `prepare_present` sobre winbuf sob CR3 do kernel (buffers 0x180000000+), sem ponteiro de usuário no handler; auditoria achou a mesma classe aberta em 83/84/97 (`winbuf_flush_rect`) — follow-up delegado. Sem erros. |

| Fix CR3 flushes 83/84/97 | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 9 | 10 | **9,5** | `winbuf_flush_rect` sob CR3 do kernel nos 3 handlers restantes (83 escalar, 84 com struct já copiado, 97 por item preservando o ramo `va` sob CR3 do chamador); auditoria confirma nenhum ponteiro de usuário dentro dos segmentos trocados. Sem erros. |

| Bug multi-janela: ABI WinInfo 116≠112 | explore (OpenCode Go / deepseek-v4.1-flash) | 10 | 10 | 10 | 10 | **10,0** | Provou por contabilidade de offsets: campo `fullscreen` a mais no WinInfo do txserver desloca todas as entradas i≥1 (tid←x, wh←ASCII do título, dirty←maximized, título perde 4 chars) — explica posicionamento, preto (blit nunca roda) e "...itulo" do print. Matemática cliente→tela correta quando os campos vêm certos. Sem erros. |

| Fix ABI WinInfo 112B (fullscreen local) | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 9 | 10 | **9,5** | `fullscreen` removido da ABI do txserver (volta a 112B idêntico ao kernel); estado vira conjunto local por tid (`FS_TIDS`) com a mesma geometria de restore via rx/ry/rw/rh; const asserts size/offset(title=36,rx=96) nos três lados. Sem erros. |

| Wave2 .txe configuracoes+monitor+player | general (OpenCode Go / qwen3.8-flash) | 10 | 10 | 10 | 10 | **10,0** | Mesmo padrão do piloto nos 3 apps (GUI 0x0 = geometria default), sidecars e limpeza pelo helper, manifests atualizados, grep de referências antigas zerado fora do escopo; build completo exit 0 com edições concorrentes presentes, stage só com .txe (magic conferido pelo gerente). Sem erros. |

| Diagnóstico overlap dock + flicker (clip reset) | explore (OpenCode Go / deepseek-v4.1-flash) | 10 | 10 | 10 | 10 | **10,0** | Ordem de desenho mapeada e causa provada: sys_fb_reset_clip dentro do loop de janelas zera o clip global no meio do pass — janelas seguintes e dock desenham sem clip e atropelam a faixa da dock; topbar antes das janelas é o segundo vetor. Experimento de 1 boot desenhado. Sem erros. |

| Fix clip reset + ordem topbar (H1/H2) | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 9 | 10 | **9,5** | Removidos set/reset de clip dentro do loop de janelas (pass clipa do início ao reset final) e wrappers mortos; topbar+volume redesenhados depois das janelas e antes da dock, sem dependência da ordem antiga. Geometria invadindo a dock segue no ticket H3 paralelo. Sem erros. |

| Sonda BUILDNUM nas telas (catálogo) | explore (OpenCode Go / claude-haiku-5-5) | 9 | 10 | 9 | 10 | **9,5** | Fonte única no kernel confirmada (boot log/verbose/logsvc corretos); divergência real achada: Configurações›Sobre lê a PRIMEIRA ocorrência de BUILD # no boot.log persistente (mostra build antigo). Sem erros. |
| H3 Clamp geometria .txe vs dock | general (OpenCode Go / GLM-5.3-flash) | 10 | 10 | 9 | 10 | **9,8** | `DOCK_RESERVE_PX=74` espelhando serverlogic (dock_y=H-74), clamp só no ramo header .txe (default intocado); Calculadora 480→474 de moldura, base exatamente em dock_y. Fallback mínimo 340 documentado. Sem erros. |

| Fix Sobre: última ocorrência BUILD # | general (OpenCode Go / claude-haiku-5-5) | 9 | 9 | 9 | 10 | **9,2** | `build_pos` absoluto resolve a sobreposição de janelas (match remontado não regride); buffer vivo reseta posição e vence. Limite de leitura 128KB mantido e declarado (log maior que isso pode esconder o boot atual). Sem erros. |
| Sonda parsers autostart txserver×shell | explore (Nvidia / nemotron-3-ultra-550b) | 9 | 10 | 9 | 10 | **9,5** | Clones exatos linha a linha (trim/comentário/limites/duplicatas), zero divergência hoje e dessincronia do EV_AUTOSTART só se manutenção futura editar um lado; custo de unificação estimado. Sem erros. |

| Sonda sys.h vs kernel (catálogo) | explore (Nvidia / poolside-laguna-xs-2.1) | 6 | 8 | 5 | 10 | **7,1** | Inventário útil com achado real (syscall 92: kernel lê `o` de r12, wrappers passam em r10 — conferido pelo gerente no frame/asm), mas 2 falsos positivos (71/72 têm braço e wrapper com outro nome; 89 está correta a4=r10/a5=r8) e 46 inferido além do texto do header. Sem erros de escrita (somente leitura). |

| Fix syscall 92 lê r10 (não r12) | general (OpenCode Go / GLM-5.3-flash) | 10 | 10 | 10 | 10 | **10,0** | 1 linha: ponteiro de saída do braço 92 passa a ler o campo r10 do SyscallFrame (a4, casamento com push order do syscall_entry e com os dois wrappers); grep confirma sem outro uso de r12 como argumento. Sem erros. |

| Sonda help×comandos terminal (catálogo) | explore (Nvidia / z-ai-glm-5.3-flash) | 9 | 10 | 9 | 10 | **9,5** | Tabela completa dos 39 comandos: df/free despacham mas fora do help, shutdown/gputeste aliases não documentados, uptime imprime o mesmo de ticks, 17 comandos com guard de espaço caem em "comando nao encontrado" sem argumento. Sem erros. |

| Sonda loader .txe truncado (catálogo) | explore (OpenCode Go / grok-4.7) | 9 | 10 | 9 | 10 | **9,5** | Tabela de vereditos por campo do header e por truncamento (arquivo<128B, corpo cortado, checksum, entry fora do RX, stack/heap abusivos): todos REJEITA LIMPO via gates antes do PML4 ou guarda RAII; dispatcher 0-3B e TXE-truncado sem spawn. Sem análogo do seg_fail do ELF. Sem erros. |

| Multi-janela: cascata + damage sem full redraw | general (OpenCode Go / deepseek-v4.1-flash) | 8 | 10 | 8 | 10 | **8,9** | Janelas novas em cascata (+24px, clamp dock/tela, só 1ª aparição por tid), cliques/foco/menus/volume com damage dirigido em vez de last_mx=-999, janela suja totalmente coberta suprimida no snapshot (parcial continua suja). Validação visual pendente no QEMU do gerente. Sem erros. |

| Wave serviços .txe (logsvc/dhcp/nettest) | general (Nvidia / qwen4-35b-a3b) | 9 | 10 | 9 | 10 | **9,5** | Conversão mínima dos 3 serviços ao padrão opt-in (inline unificado no helper só nestas chamadas), paths do kmain atualizados, grep zerado, stage só com .txe e verify-elf 3/3; sinalizou edição paralela alheia no terminal sem tocá-la. Sem erros. |

| Sonda observabilidade rejeições .txe (catálogo) | explore (OpenCode Go / mimo-v2.6-flash) | 4 | 2 | 4 | 7 | **4,3** | Entregou panorama genérico do repo em vez da tabela pedida (validação→log→observável/silencioso em txeexec.rs/syscall.rs); não respondeu à sonda e ainda trocou atribuições de syscalls de rede (103/120). Sem timeout, sem edição. Reteste P com formato estrito antes de qualquer ticket maior. |

| Reteste Mimo: tabela de logs do loader .txe | explore (OpenCode Go / mimo-v2.6-flash) | 9 | 10 | 9 | 10 | **9,5** | Sob escopo estrito entregou a tabela exata: txeexec.rs não tem nenhum print (grep 0) e os 24 motivos de rejeição colapsam no `[KLOG] exec: load fail <path>` do dispatcher; só "formato desconhecido" tem motivo próprio. Recomendação de log mínimo por motivo no padrão existente. Sem erros. |

| Log por motivo de rejeição no loader .txe | general (OpenCode Go / mimo-v2.6-flash) | 9 | 10 | 9 | 10 | **9,5** | 24 `swrite` `[KLOG] txe: <motivo>` aditivos em txeexec.rs (magic/version/header_size separados com curto-circuito idêntico), nenhum Err/Ok/guarda/checksum alterado e dispatcher intocado; strings `mem_size`/`va` colidem entre overflow e alinhamento/teto (declarado). Sem erros. |

| Conclusão do fix help/guards/uptime do terminal | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 9 | 10 | **9,5** | Retomou a edição parcial do agente anterior sem duplicar (help/df/free/aliases e 6 guards conferidos no diff); completou os 11 guards bare restantes e separou `uptime` (d/h/min, unidade de 10ms conferida) de `ticks` byte a byte. Entregue em ~1 min do ping, dentro da regra dos 5 min. Sem erros. |

| Sonda mínima TOPBAR_H/DOCK_H (catálogo) | explore (Nvidia / nemotron-3.5-lightning-30b) | 10 | 10 | 10 | 10 | **10,0** | Respondeu sem erro de saldo/token (grátis na prática neste setup): TOPBAR_H=24 e DOCK_H=64 com as 4 citações exatas (serverlogic:21-22, txserver:31-32), conferidas pelo gerente. |
| Sonda mínima BUILDNUM (catálogo) | explore (Google / gemini-flash-lite-latest) | 10 | 10 | 10 | 10 | **10,0** | Respondeu sem erro de saldo/token (grátis na prática): include de build/buildnum.rs em kmain.rs:30 e TRIXIE_BUILD_NUM em :643, conferidos. |

| Sonda mínima janela VA do .txe (catálogo) | explore (Nvidia / inkling-2-small) | 10 | 10 | 10 | 10 | **10,0** | Respondeu sem erro de saldo/token (grátis na prática): TXE_LOAD_BASE 0x0100_0000 (:19) e TXE_IMAGE_END 0x0F00_0000 (:20), com a ressalva correta de que STACK_TOP é outro teto. Conferido. |

| Sonda mínima WinInfo 112B (catálogo) | explore (Nvidia / nemotron-3-nano-omni-30b) | 10 | 10 | 10 | 10 | **10,0** | Respondeu sem erro de saldo/token (grátis na prática): 112 bytes com as 3 definições exatas (syscall.rs:1204, txserver:184, trixiesell:75), conferidas. |

| Sonda mínima flag NO_WINDOW (catálogo) | explore (Google / gemma-4-26b-a4b-it) | 9 | 10 | 10 | 10 | **9,8** | Respondeu sem erro de saldo/token (grátis na prática): NO_WINDOW=2 (1<<1) em txeexec.rs:14, conferido; a validação citada foi a do mk_txe.py:107, não a do loader. |

| Sonda mínima stack_size default do mk_txe (catálogo) | explore (Google / gemma-4-31b-it) | 10 | 10 | 10 | 10 | **10,0** | Respondeu sem erro de saldo/token (grátis na prática): default 65536 em scripts/mk_txe.py:423, conferido. |

| Wave .txe Terminal+GPUTest | general (Nvidia / qwen4-35b-a3b) | 9 | 10 | 9 | 10 | **9,5** | Conversão mínima dos dois ao padrão opt-in (GUI 0 0 justificado: sem geometria declarada, kernel mantém default), manifest e 4 paths (builtin, 2 self-respawns, $SHELL informativo) atualizados, grep zerado, stage só com .txe e verify-elf 2/2; respondeu à cobrança dos 5 min com parcial honesta e concluiu. Sem erros. |

| Auditoria host Web (TF-JS) | explore (Google / gemini-flash-lite-latest) | 9 | 10 | 10 | 10 | **9,8** | Mapeou navigate→relayout→run_scripts e todos os tetos com linhas conferidas: MAX_SRC/SCRIPT_MAX_BYTES 64KiB (script maior é truncado/pulado), MAX_DOM_EL/MAX_DOM 64, PAGE_CAP 100MiB, MAX_TIMERS/EVENTS 64, MAX_OBJS 32/MAX_VARS 96; fetch/XHR/Promise inexistentes no engine. Sem erros. |

| Diagnóstico freeze #GP ao reabrir Web | general (OpenCode Go / deepseek-v4.1-flash) | 10 | 10 | 10 | 10 | **10,0** | Provou a cadeia completa com nm/objdump: PML4[0] do 2º Web corrompida (phys não-canônico 0x000FFFFFFFFFF000) ⇒ #GP em vmm_virt_is_user_in (0x12bc8b, kernel — não ELF); handler classifica como exceção de kernel (cs=8, rip!=entry) e o dump refaz o mesmo walk ⇒ #GP aninhado recursivo sem guarda, nunca chega ao bugcheck. CR3s distintos descartam reuso direto do mesmo PML4; corrupção pós-free do 1º Web (exit(101) só zumbifica; reap é tardio via win_list) é o candidato. Experimento de 1 boot desenhado. Sem erros. |

| Especificação fase 2 limites host (TF-JS) | explore (Google / gemini-flash-lite-latest) | 9 | 8 | 9 | 10 | **9,0** | Achou também MAX_EXT_SCRIPTS=8 e provou os buffers de fetch em heap (Vec sbuf); recomendou crescer MAX_SRC+SCRIPT_MAX_BYTES juntos para 256–512KiB e DOM 64→256/512 com alerta de BSS. Seção de risco de heap curta. Sem erros. |

| Auditoria gaps engine JS (TF-JS) | explore (Nvidia / nemotron-3-ultra-550b) | 10 | 10 | 9 | 10 | **9,8** | Inventário completo existe/falta com linhas (Num i32, sem arrow/classes/destructuring/??/?./módulos/Promise/fetch/XHR/Map/RegExp) e backlog P0–P2 priorizado com esforço, ponto de inserção e teste mínimo por item; notas críticas corretas (sem GC, snapshot de callback, DOM sem árvore). Conferido por amostragem. Sem erros. |

| Custo DOM/engine (TF-JS) | explore (Google / gemini-flash-lite-latest) | 7 | 8 | 6 | 10 | **7,8** | Ordem de crescimento e conclusão BSS×heap corretas (DOM_EL estático com 35+ usos vs Js Boxado), mas errou a conta do JsObj (usou 32 chaves onde MAX_KEYS=16: ~688B, não ~1072B) e assumiu padding de layout C num DomEl sem repr(C). Números devem ser recalculados na implementação. Sem erros de escrita. |

| Especificação sintaxe P0 arrow/??/?. (TF-JS) | explore (Nvidia / nemotron-3-ultra-550b) | 9 | 10 | 8 | 10 | **9,3** | Tracejou o consumo atual dos três no parser (assign:686-725 perde o `=>`, guarda de `??` em :756 descarta o RHS, postfix lê prop vazia no `?.`) com intervenções mínimas plausíveis; errou a ordem do `?.` (propôs tratar `.?`; o correto é peek `?`+`.` antes do ponto — corrigido pelo gerente no ticket da implementação). Sem erros de escrita. |

| Fix anti-freeze loop de exceção (vmm+idt) | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 9 | 10 | **9,5** | phys validado antes de cada deref nos walks de vmm_virt_is_user_in/to_phys_in (teto pmm_total_memory, já existente) e guarda de reentrância EXC_DIAG_BUSY nos 3 dumps, sem tocar classificação/formato; builds limpos declarados. Não corrige a origem (PML4 corrompida) — ticket seguinte de instrumentação delegado. Sem erros. |
| Especificação classes+destructuring (TF-JS) | explore (Nvidia / nemotron-3-ultra-550b) | 9 | 10 | 8 | 10 | **9,3** | Tracejou classe virando object literal e `this` descartado (assign:730), param pattern "funcionando por acidente" em parse_func_params, e desenhou herança-por-cópia com `this` temporário em call_func (limites declarados); spec de exemplo tem stub de chave-string inconsistente com o texto. Sem erros de escrita. |

| Especificação Promise+fetch (TF-JS) | explore (Nvidia / nemotron-3-ultra-550b) | 8 | 10 | 7 | 10 | **8,8** | Desenho coerente (tabela JsPromise, microtasks drenadas em run/poll_timers/dispatch_event, contrato fetch_start/resolve_fetch, fatias F1–F4 com testes), mas subestimou o custo: Val tem ~264B (não 4B) ⇒ Promise+microtasks ≈150KB de heap/sessão, não ~2KB; e o "engine para e devolve controle" do fetch síncrono precisa virar fila de pendentes drenada pelo host. Sem erros de escrita. |

| Instrumentação DIAG-PML4 (origem da corrupção) | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 9 | 10 | **9,5** | 45 inserções só de logs nos pontos exatos (new/exec_after_elf/release/reap_task/tick_defer/reap_zombies/win_list dead) + análise honesta sem boot: dois vetores nomeados com linha — release sem validar entradas e PMM que detecta double-free mas coalesce mesmo assim (pmm.rs:476); roteiro de boot com separador das classes. Sem erros. |

| Mapa do harness de testes do engine (TF-JS) | explore (Nvidia / nemotron-3-ultra-550b) | 8 | 9 | 8 | 10 | **8,8** | Provou que as suítes antigas (/tmp/opencode/jstest) não existem mais e especificou harness standalone por include! do js.rs (autossuficiente: APIs new/run/set_now_ms/poll_timers/dispatch_event/dom_* conferidas por amostragem) com tabela de casos por fase pronta para a Qwen executar. Sem erros de escrita. |

| Fix PMM double-free não coalesce | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 9 | 10 | **9,5** | Em free parcial/total o código agora libera só as páginas ainda USED bit a bit (bitmap), sem coalescer bloco duplicado nem double-add no contador; caminho normal e log/gate intactos, sem early-return (lock sempre liberado no fim). Elimina o vetor concreto de entrega dupla de página; origem do freeze segue não reproduzida. Sem erros. |

| Mapeamento fase 1 TF-JS (limites+floats) | general (Nvidia / qwen4-35b-a3b) | 10 | 8 | 10 | 10 | **9,5** | Respondeu à cobrança dos 5 min com parcial honesta 100% mapeada e linhas conferidas: MAX_SRC 64KiB com truncamento em run():258 (Js já Boxado no heap — crescer não toca BSS), host pula externo >64KiB mas inline só trunca no engine; floats inexistentes de fato (decimal truncado no lexer :1385, expoente não consumido, JSON trunca). Plano próprio next: Vec em src + teto 1MiB e variante NumF(f64) com formatter round-trip sem libm. Sem erros. |

| Fix serial intercalado (atomicidade de escrita) | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 9 | 10 | **9,5** | Achou o vazamento real: swrite/syscall1 já eram atômicos sob SERIAL_LOCK, mas write_raw_cstr (sched) e write_nolock_cstr (exceções) escreviam sem lock; agora dono-por-CPU com bypass p/ exceção (sem deadlock) e try-acquire nos caminhos nolock. Atomicidade por chamada, não por linha lógica composta — declarado. Sem erros. |

| Visual: título da página (1ª implementação) | general (Nvidia / nemotron-3-ultra-550b) | 8 | 9 | 9 | 10 | **9,0** | Mapeou que título na tab strip (extract_title+navigate) e scrollbar proporcional já existiam; adicionou safety net pós-relayout de 3 linhas (cobre meta refresh) e provou que não há syscall runtime de título (tab strip custom substitui a title bar). A melhoria visual concreta (placeholder de imagem quebrada) foi delegada na sequência. Sem erros. |

| Visual: placeholder de imagem quebrada | general (Nvidia / nemotron-3-ultra-550b) | 9 | 10 | 9 | 10 | **9,5** | Mapeou os pontos de falha (HTTP≠200, decode, formato) e o draw que pulava; agora a falha desenha caixa com borda e alt truncado (32B no ImgRef, +132B de BSS) reusando fx_fill/fx_text_scaled, sucesso inalterado. Sem erros. |

| Harness+baseline fase 1 TF-JS (parcial) | general (Nvidia / qwen4-35b-a3b) | 9 | 7 | 10 | 10 | **9,0** | Respondeu à cobrança com harness host funcionando e baseline real de 29 casos salvo (prova os buracos: 1.5→1, 1e3→1, parseFloat undefined, 1==1.5 true, script 91KB truncado), Js=539248B; formatter/fsqrt desenhados e verificados no papel antes de tocar o arquivo. Implementação autorizada na sequência. Sem erros. |

| Backlog HTML/CSS (TF-HTML) | explore (Google / gemini-flash-lite-latest) | 7 | 7 | 6 | 10 | **7,5** | P0 correto (margens verticais ignoradas) com linhas da cascata, mas inventário com erros provados pelo gerente: JPEG não decodifica (main.rs:2643/5244), `select` não tratado, e :first-child/:last-child existem (sel_pseudo 1319/1728) e foram perdidos; backlog curto (3 itens). Sem erros de escrita. |

| Especificação margens verticais (TF-HTML) | explore (Google / gemini-flash-lite-latest) | 8 | 9 | 8 | 10 | **8,8** | Traço de origem das linhas (layout_html/LINES/flush_line) e regra simples coerente (px/16 clamp 0..4, colapso pelo maior, hide zera, topo clampado) com teste sintético verificável; errou um detalhe provado pelo gerente: margin-top/bottom nem são parseados hoje (grep zero; shorthand só extrai o left) e Style não tem campo vertical — a implementação precisa criar os dois. Sem erros de escrita. |

| DOM host 64→256 medido (TF-HTML) | general (Nvidia / nemotron-3-ultra-550b) | 9 | 10 | 9 | 9 | **9,3** | Mediu size_of::<DomEl>()=264 via log do compilador (não assumiu layout), cresceu p/ 256 dentro do orçamento (+49,5KiB) e ainda moveu buffers de hidden de stack (~8,7KiB/frame) p/ estáticos BSS — total +58KiB BSS com stack aliviado; log de medição removido pelo gerente antes de integrar. Sem erros. |

| Margens verticais CSS + fix colapso (TF-HTML) | general (Nvidia / nemotron-3-ultra-550b) | 8 | 10 | 8 | 10 | **9,0** | Parse+cascata+emissão completos (campos no Style/CssRule, shorthand com top/bottom, hide zera, topo clampado); 1ª versão do colapso errava margem isolada (teste só cobria caso pré-semeado — achado do gerente); fix por varredura de brancas existentes fecha os 6 casos tracejados. Build limpo. Sem erros persistentes. |

| Bordas CSS básicas (TF-HTML) | general (Nvidia / nemotron-3-ultra-550b) | 8 | 10 | 8 | 10 | **9,0** | Parse completo (shorthand/laterais, cor via parse_color, +~3,8KiB) desenhado fiel ao modelo de linhas (left/right por linha, top na 1ª, bottom na última). Duas rodadas de correção do gerente: bottom incondicional no pop + rastreamento global sem aninhamento; depois flush apagando marcação em linha não-flushada — resolvidos com cur_style/stack por elemento e pendente consumido no flush da linha certa. Sem erros persistentes. |

| Tabelas em grade básica (TF-HTML) | general (Nvidia / nemotron-3-ultra-550b) | 8 | 9 | 8 | 10 | **8,8** | 1ª rodada declarou bloqueio provado (errado: o loop tem html+i p/ pré-scan de contagem — corrigido pelo gerente); rodada 2 implementou count_table_cols (profundidade de aninhamento, teto 32KiB, fallback tab-24, aninhada reusa largura do pai) com alvos por coluna. Conta células pelos fechamentos (omissão de </td> subconta) — limitação aceita. Sem erros persistentes. |

| PMM free-lists por ordem (etapa 1 memory manager) | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 9 | 10 | **9,5** | Listas por ordem 0..10 (88B de cabeças, next no offset 0 da página livre) sobre o bitmap como fonte da verdade: alloc com split empurrando buddies, free com coalesce real removendo o buddy da lista, divergência cai p/ rebuild, double-free parcial fora das listas; semântica/API preservadas, sem log em caminho quente. Boot de validação pendente (imagem completa espera a fase 1 do JS compilar). Sem erros. |

| Implementação fase 1 engine: floats + src Vec 1MiB (TF-JS) | general (Nvidia / qwen4-35b-a3b) | 9 | 9 | 10 | 10 | **9,5** | NumF(f64) completo com harness antes→depois executado (0.1+0.2=0.30000000000000004 idêntico ao V8, 1e3, parseFloat, JSON decimal, IEEE NaN/Infinity, script 91KB inteiro; arena Js até DIMINUIU 539248→479632B) e correção factual à cobrança do gerente: os 4 erros de build são duplicatas do SelectField WIP de outro agente no main.rs, não do js.rs (provado com jscheck no_std EXIT=0). Build do crate aguarda o fix alheio p/ integrar. Sem erros próprios. |

| <select> básico (TF-HTML) | general (Nvidia / nemotron-3-ultra-550b) | 7 | 8 | 6 | 9 | **7,5** | Pré-scan de options, persistência por dom_id, submit e ciclo por clique funcionais e conferidos; mas a 1ª rodada afirmou encoding/handler inexistentes no código (reprovado com grep), deixou duplicatas quebrando o build alheio, e o gerente corrigiu o dom_id do evento na integração. Warnings novos(cosmeticos) nas linhas do select. Sem erros persistentes após as correções. |

| Diagnóstico+mitigação regressão de boot PMM | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 9 | 10 | **9,5** | Achou no serial o que o gerente não viu no grep: partição não montou (EXT2 nao encontrado após alloc do blk cache via scan+rebuild em runtime) — launch_graphics_server nem rodou. Mitigação: rebuild_free_lists só limpa cabeças (sem escrever next em páginas livres no init/fallback); alocações iniciais voltam ao scan, listas só recebem frees de runtime. Causa exata da página corrompida segue aberta p/ experimento seguinte. Sem erros. |

| Heap segregado por classes (etapa 2 memory manager) | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 9 | 10 | **9,5** | Classes pow2 64B..1GiB (200B de cabeças, next no payload), split ao roubar de classe maior, kfree com detecção de double-free ANTES de inserir e coalesce só da mesma classe com remoção segura; slab ≤1KiB e proteções DIAG-HEAP intactos, API preservada. Custo declarado: estatísticas passam a contar capacidade da classe. Sem erros. |

| Fase 2 host: limites de script (TF-JS) | general (Nvidia / nemotron-3-ultra-550b) | 9 | 10 | 9 | 10 | **9,5** | SCRIPT_MAX_BYTES 64→512KiB, FETCH_CAP 576KiB e MAX_EXT_SCRIPTS 8→16, com auditoria sem outros tetos no caminho e pico de heap declarado (~577KiB/script sequencial, sbuf reutilizado); comportamento ≤64KiB inalterado. Sem erros. |

| Line-height no modelo de linhas (TF-HTML) | general (Nvidia / nemotron-3-ultra-550b) | 8 | 10 | 8 | 10 | **9,0** | Parse unitless/px na cascata, altura por linha (+512B), Y cumulativo único p/ draw/hit-test/scrollbar; 1ª versão mantinha view_lines por contagem fixa (overflow do card com lh>1 — achado do gerente), corrigida com view_lines efetivo por altura e clamp no draw. Limitações declaradas (sem em/rem/%, pre ignora). Sem erros persistentes. |

| Especificação flexbox no modelo de linhas (TF-HTML) | explore (Nvidia / nemotron-3-ultra-550b) | 8 | 9 | 7 | 10 | **8,5** | Diagnóstico correto do single-pass (medição prévia p/ justify, quebra entre itens p/ wrap) e camadas honestas até a reescrita com árvore de caixas; trace de draw errado (deslocar SEGS não move o texto da linha — justify se faz no layout inserindo espaços, corrigido pelo gerente no ticket de implementação). Sem erros de escrita. |

| Sintaxe P0 arrow/??/?. + MAX_DOM 256 (TF-JS fase 2 engine) | general (Nvidia / qwen4-35b-a3b) | 9 | 10 | 10 | 10 | **9,8** | Arrow (ident/params/bloco/expressão via expr_body, async tolerado), ?? com nullish_() próprio e ?. com consumo íntegro da cadeia + refatoração member_after_dot que corrigiu arr?.[1]; MAX_DOM 64→256 no heap (+69888B = 192×364 medidos); harness 47 casos com zero divergência nos 32 antigos — jscheck no_std verde (crate aguarda main.rs alheio p/ build completo). Sem erros. |

| FT-K1 dono-por-página + release validado | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 9 | 10 | **9,5** | Tags de dono 2 bits/página (bitmap paralelo dimensionado pela RAM, ~128KiB em 2GiB) marcadas no alloc/map_page_in_raw/init (boot/kernel), free barrado com dono errado no padrão seguro bit-a-bit + log throttled, e release de PML4 validando phys antes de cada deref (subárvore inválida é pulada). Risco residual declarado: mapeamento user fora de map_page_in_raw cairia como KERNEL e seria barrado com log. Sem erros. |

| Sonda mínima FxInfo 32B (catálogo) | explore (OpenCode Go / beam-contributor) | 10 | 10 | 10 | 10 | **10,0** | Respondeu sem erro (contributor gratuito segundo o usuário): 32B somados campo a campo com as 3 definições exatas e a divergência real pad(kernel) vs bpp(user) no offset 28, conferido. |

| Sonda mínima MAX_STEPS do JS (catálogo) | explore (OpenCode Go / iceman-contributor-free) | 10 | 10 | 10 | 10 | **10,0** | Respondeu sem erro (contributor gratuito segundo o usuário): definição/reset/run-check/decremento por statement nas linhas exatas (111/381/387/496-497) e comportamento correto (aborta silencioso sem exc, sem travar). Conferido. |

| Auditoria stacks dos apps .txe | explore (OpenCode Go / beam-contributor) | 9 | 10 | 9 | 10 | **9,5** | Todos os 12 .txe com stack 64KiB e o suspeito certo provado: collect_entries recursiva do Arquivos com [VfsNode;96]≈7,3KiB/frame × até 9 frames ≈65,7KiB > stack (conferido: VfsNode 76B, depth≤8); Editor (~46KiB) e Terminal (~38KiB) logo atrás. Veredito correto: guarda só transforma overflow em fault — a cura é heap/iterativo. Sem erros. |

| Fix stack do Arquivos (nodes no heap) | general (OpenCode Go / beam-contributor) | 10 | 10 | 10 | 10 | **10,0** | 1 linha: [VfsNode;96] sai da stack p/ Vec no heap por frame de recursão (frame de ~7,3KiB vira ~24B de metadados); semântica, limites e ordem idênticos. Build reverificado pelo gerente. Sem erros. |

| Mapeamento stack-guarda (FT-K) | general (Nvidia / qwen4-35b-a3b) | 9 | 8 | 10 | 10 | **9,3** | Mapa completo conferido: kstack de 16 págs contíguas sem guarda (estouro cai na alocação vizinha do PMM); user stack já tem guarda natural NÃO mapeada destruída pelo demand-grow — correção mínima é recusar o grow p/ stack (morte pela exceção existente). Kernel: guarda por unmap exige split de huge page em vmm.rs (unmap recusa hoje, confirmado) → contenção por página extra morta + canário checado no funil único terminate_task_locked. Desenho E1–E7 aprovado. Sem erros. |

| Stack-guarda kernel+user (FT-K) | general (Nvidia / qwen4-35b-a3b) | 9 | 10 | 9 | 10 | **9,5** | Kernel: alloc de 17 págs entrega 16 úteis + página-guarda morta com canário de 8B no topo (zero falso positivo provado por trace), free_kstack nos 8 pontos sem vazar guarda, checagem no funil único terminate_task_locked. User: demand-grow recusado p/ janela de stack ⇒ página abaixo do fundo declarado é guarda real não-mapeada e estouro morre pela exceção existente (heap/BSS mantêm grow). Guarda por falha no kernel exigiria split de huge page no vmm — reportado, não editado. Sem erros. |

| Sonda mínima syscall ps/TaskInfo (catálogo) | explore (OpenCode / crux-alpha-free) | 10 | 10 | 10 | 10 | **10,0** | Respondeu sem erro (free no nome/provider): syscall 42, buffer [TaskInfo;32]=2048B no terminal, clamp de 128 no kernel e structs idênticas de 64B nos dois lados — tudo conferido linha a linha. |

| Spec inserção justify (divisão flex) | explore (Google / gemini-flash-lite-latest) | 9 | 10 | 9 | 10 | **9,5** | Matemática fechada (free sobre o conteúdo, inserções de trás p/ frente, resto do space-between nos últimos gaps, SEG deslocado ×8px) com os tetos reais conferidos (PageLine.text=192B em main.rs:573). Sem erros. |

| Mapa host do fetch F3 (divisão Promise) | explore (OpenCode Go / iceman-contributor-free) | 9 | 9 | 10 | 10 | **9,5** | Transporte reutilizável mapeado (http_fetch_into síncrono com redirect molde fetch_script_src, resolvedor parse_url existente), ponto de dreno correto no poll_timers do app_main com o mesmo pós-processamento de dispatch, e fetch_start/resolve/reject confirmados inexistentes no engine. Riscos de bloqueio/reentrância nomeados. Sem erros. |

| Checklist K2 freelists (divisão kernel) | explore (OpenCode Go / beam-contributor) | 9 | 10 | 9 | 10 | **9,5** | Mapeou as estruturas vivas não-rastreadas que o rebuild antigo corrompia (multiboot/módulos, ACPI, framebuffer, initramfs, heap inicial, DMA_BOUNCE, cache blk), o ponto seguro de religar (pós-reservas/marcações, nunca durante alloc) e invariantes por função, com marcos de log exatos conferidos (buddy+bitmap:582, DOUBLE FREE:655, OWNER ERR:681) e critério de rollback de 1 boot. Sem erros. |

| Auditoria fronteiras flex (divisão) | explore (OpenCode Go / iceman-contributor-free) | 9 | 10 | 9 | 10 | **9,5** | Mapeou nascimento/morte dos itens sobre o WIP atual da Crux (push/pop/flush) e as 3 armadilhas reais: emit_margin_lines flushando no meio do item, item partido pela quebra natural, e flex aninhado sobrescrevendo o estado global sem restaurar o pai — todas repassadas à implementadora. Sem erros. |
| Auditoria consumidores SEGS (divisão flex) | explore (OpenCode Go / beam-contributor) | 8 | 9 | 8 | 10 | **8,8** | Unidades confirmadas (SEG em px, consumidores convertem) e ajuste único no flush (deslocar x0/x1 dos SEGS à direita de cada inserção), com atenção à criação dos SEGS flex pré-shift; linhas citadas já derivaram com o WIP em edição. Sem erros. |

| Proposta de design Configurações (teste) | explore (Google / gemini-flash-lite-latest) | 6 | 7 | 5 | 10 | **7,0** | Estrutura (sidebar+cards, tabs) e gaps reais certos (respiro entre cartões, sem scroll, COL_DIM baixo contraste), mas paleta inventada de referência externa em vez das constantes do arquivo (BG/CARD/ACCENT todos errados) e item já existente vendido como novo (raio 8 já usado em :968). V2 cobrada com valores reais. Sem erros de escrita. |

| Proposta design Configurações v2 (teste) | explore (Google / gemini-flash-lite-latest) | 6 | 6 | 7 | 10 | **7,3** | Constantes agora corretas (COL_TEXT2 0xC8C8C8 confere), mas a "fatia 1" só reafirma o que já existe (fundo COL_BG em :1652, raio 8) e perde o scroll que já existe nas abas 1/2/4/5 — nenhum diff de espaçamento provado. Design NÃO provado; único item real (contraste de cabeçalhos) delegado ao Beam. Sem erros de escrita. |

| Contraste cabeçalhos Configurações | general (OpenCode Go / beam-contributor) | 10 | 10 | 10 | 10 | **10,0** | Classificou todos os usos de COL_DIM (2 cabeçalhos de cartão/seção → COL_TEXT2; resto mantido por ser texto terciário/ambíguo, declarado) e aplicou exatamente 2 trocas. Build reverificado. Sem erros. |

| Promise core F1+F2 (TF-JS) | general (Nvidia / qwen4-35b-a3b) | 9 | 10 | 10 | 10 | **9,8** | JsPromise+microtasks com contas de bytes medidas (+37KiB de arena, Js 549520→587384), then/catch/finally encadeando, resolve/reject/all, executor síncrono; achou e corrigiu 3 bugs do próprio desenho (microtask dupla via flag ran, reações perdidas via peek no budget, arg vazio comendo a cadeia) + 1 classe pré-existente declarada (Math/String/Number com arg vazio). Harness 65 casos zero divergência; crate web verde reconfirmado pelo gerente. Sem erros. |

| K2 free-lists religadas + roteamento de donos | general (OpenCode Go / deepseek-v4.1-flash) | 7 | 6 | 7 | 8 | **7,0** | Roteamento de donos correto e validado em boot (zero OWNER ERR, era a causa do spam), MAS a religação populando listas com next escrito nas páginas livres QUEBROU o mount EXT2 de novo (gate do gerente pegou, revert do rebuild feito pelo gerente e revalidado). K2b delegada: next em array lateral paginado, nunca dentro das páginas livres. |

| K2b freelists com array lateral (FT-K) | general (OpenCode Go / deepseek-v4.1-flash) | 7 | 6 | 7 | 8 | **7,0** | Array lateral correto por construção (nenhuma escrita em página livre, conferido), MAS popular as listas no init voltou a quebrar o mount EXT2 em boot (gate do gerente pegou; revert do gerente revalidado limpo). Causa não era (só) a escrita nas páginas: primeiras alocações via lista no boot já corrompem o caminho de disco. K2c delegada p/ isolar a alocação culpada. |

| K2c freelists ascendentes (FT-K) | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 9 | 10 | **9,5** | Causa isolada nos boots comparativos do gerente (listas LIFO do topo da RAM vs scan baixo; dma_bounce alto quebrava o mount) e corrigida por desenho: listas ordenadas por endereço com cauda por ordem e buddy_alloc escolhendo o menor head entre TODAS as ordens >= pedida (split a partir do bloco baixo) — reproduz a localidade do scan; DIAG-K2C removido por completo. Boot é o juiz. |

| Flexbox fatia 1 (TF-HTML) | general (OpenCode / crux-alpha-free) | 9 | 10 | 9 | 10 | **9,5** | display:flex/row com filhos sem newline entre si, fronteiras registradas por item na linha e justify (start/center/end/space-between) por inserção de espaços no flush de trás p/ frente com cap do buffer; aninhamento com restauração do ancestral, item partido entre linhas com split de fronteira, SEGS deslocados (link em item justificado acerta o clique); WIP quebrado da agente anterior limpo sem deixar rastro. Limitações declaradas (sem wrap-entre-itens/gap/order/align-items, whitespace soma 1 ao gap). Build reverificado pelo gerente. Sem erros persistentes. |

| Fix stack do Editor (heap) | general (OpenCode Go / beam-contributor) | 9 | 10 | 9 | 10 | **9,5** | Struct do Editor (~46KiB) passa a Box via alloc_zeroed e buffers de load/save viram Vec no heap; nenhum frame >~1KiB no caminho principal, semântica idêntica (build reverificado pelo gerente). Cura a morte por estouro de stack vista na sessão interativa. Sem erros. |

| Fix teto físico + promoção FX (FT-K) | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 9 | 10 | **9,5** | phys_range_ok passa a usar o topo físico (TOTAL_PAGES×4KiB) em vez da soma de regiões — cobre walks e release de uma vez, contabilidade (syscall 69/mem) preservada; OWNER ERR era a arena FX: winbufs do kernel mapeados com FLAG_USER eram promovidos a USER_PAGES no map e liberados como KERNEL pelo irongfx — promoção agora exclui a arena FX, alinhada ao release. Tabela completa de callers no relatório. Sem erros. |

| Fix teto físico (folhas identidade) + stacks 256KiB | general (OpenCode Go / deepseek-v4.1-flash) | 9 | 10 | 9 | 10 | **9,5** | Causa do release-invalida: split da huge identity no topo da pilha cria PT privada com 511 folhas phys==va acima do phys_limit derivado do max_addr — walk pulava range-check antes do guard de identidade; ordem invertida (identidade pula antes), semântica de free inalterada. Stacks: default do mk_txe e ELF legado sobem p/ 256KiB com coerência da recusa de grow provada por trace (fundo declarado ≤ janela). Sem erros. |

| Stacks 512KiB (mk_txe default + ELF legado) | general (OpenCode Go / deepseek-v4.1-flash) | 10 | 10 | 10 | 10 | **10,0** | Diff mínimo nos 3 pontos (default 524288 verificado por --verify-elf, ELF 128 páginas, comentário do sched) com trace de coerência do grow nos 3 endereços provando guarda íntegra e heap/BSS inalterados; custo eager declarado (+256KiB/app). Sem erros. |

| Dieta de stack do Web (Layout no heap) | general (OpenCode Go / beam-contributor) | 9 | 10 | 9 | 10 | **9,5** | Maior ofensor confirmado: struct Layout local de ~78KiB (siblings_buf 24×16 ElemInfo) + older_siblings ~3KiB + line_y 2KiB movidos p/ heap (Box via alloc_zeroed com init campo a campo conferido, Vec nos outros dois); caminho navigate→relayout→draw fica ≪256KiB. Sem erros. |

## Por agente/servidor (agregado)

| Agente | Servidor / modelo | Entregas | Nota média | Confiança |
|---|---|---:|---:|---|
| explore | OpenCode Go / beam-contributor | 4 | 9,5 | Média (amostra 4) — gratuito segundo o usuário; pool preferencial |
| general | OpenCode Go / beam-contributor | 4 | 9,8 | Média (amostra 4) — fixes pontuais; gratuito segundo o usuário |
| explore | OpenCode Go / iceman-contributor-free | 3 | 9,7 | Média (amostra 3) — gratuito segundo o usuário; pool preferencial |
| explore | OpenCode / crux-alpha-free | 1 | 10,0 | Baixa (amostra 1) — sonda mínima; free no provider, respondeu sem erro |
| general | OpenCode / crux-alpha-free | 1 | 9,5 | Baixa (amostra 1) — 1ª implementação (flex); free no provider |
| explore | OpenCode Go / muse-ember-1.1 | 4 | 9,9 | Média (amostra 4) |
| general | OpenCode Go / muse-ember-1.1 | 6 | 9,7 | Média (amostra 6) |
| general | OpenCode Go / GLM-5.3-flash | 15 | 9,7 | Média (amostra 15) |
| explore | OpenCode Go / GLM-5.3-flash | 3 | 9,9 | Média (amostra 3) |
| general | Nvidia / kimi-k3.1-pro | 0 (timeout) | — | Tentativa falha: timeout no servidor, sessão interrompida pelo gerente, nenhuma edição entregue; ticket reatribuído ao DeepSeek. Não delegar sem reteste. |
| explore | Google / gemini-3.5-flash-lite | 1 | 8,1 | Baixa (amostra 1) |
| general | Google / gemini-3.5-flash-lite | 2 ok + 2 reprovadas (R2) | 6,1 | Suspenso para implementação após 2 falhas no mesmo ticket (sem diff; prova falsa sem ler a constante). Só reteste P de leitura/auditoria. |
| general | OpenCode Go / deepseek-v4.1-flash | 34 | 9,2 | Média (amostra 34) |
| explore | OpenCode Go / minimax-m3.1-flash | 1 | 9,5 | Baixa (amostra 1) |
| explore | OpenCode Go / claude-haiku-5-5 | 1 | 9,5 | Baixa (amostra 1) |
| general | OpenCode Go / claude-haiku-5-5 | 1 | 9,2 | Baixa (amostra 1) |
| explore | Nvidia / nemotron-3-ultra-550b | 7 | 9,1 | Média (amostra 7) — TF-JS/TF-HTML ativa; grátis na prática |
| general | Nvidia / nemotron-3-ultra-550b | 9 | 9,0 | Média (amostra 9) — implementações web; grátis na prática |
| explore | Nvidia / nemotron-3.5-lightning-30b | 1 | 10,0 | Baixa (amostra 1) — sonda mínima; grátis na prática |
| explore | Google / gemini-flash-lite-latest | 9 | 8,5 | Média (amostra 9) — TF-JS/TF-HTML ativa; grátis na prática |
| explore | Nvidia / inkling-2-small | 1 | 10,0 | Baixa (amostra 1) — sonda mínima; grátis na prática |
| explore | Nvidia / nemotron-3-nano-omni-30b | 1 | 10,0 | Baixa (amostra 1) — sonda mínima; grátis na prática |
| explore | Google / gemma-4-26b-a4b-it | 1 | 9,8 | Baixa (amostra 1) — sonda mínima; grátis na prática |
| explore | Google / gemma-4-31b-it | 1 | 10,0 | Baixa (amostra 1) — sonda mínima; grátis na prática |
| explore | Google / gemini-flash-latest | 0 (timeout ×2) | — | Desclassificado: sonda NetInfo busy ~10h sem entrega; sessão finalizada em 31/dez. |
| explore | Nvidia / nemotron-3.5-bolt-e4b | 0 (timeout) | — | Suspenso: sonda mínima busy ~10h sem entrega; finalizada em 31/dez; grátis não comprovado. |
| explore | Nvidia / step-5-preview | 0 (timeout) | — | Suspenso: sonda mínima busy ~10h sem entrega; finalizada em 31/dez; grátis não comprovado. |
| explore | Google / gemini-pro-latest | 0 (timeout) | — | Suspenso: sonda mínima busy ~10h sem entrega; finalizada em 31/dez; grátis não comprovado. |
| explore | Nvidia / poolside-laguna-xs-2.1 | 1 | 7,1 | Baixa (amostra 1) |
| explore | OpenCode Go / grok-4.7 | 1 | 9,5 | Baixa (amostra 1) |
| explore | OpenCode Go / mimo-v2.6-flash | 2 | 6,9 | Baixa (amostra 2) — sondas P com formato explícito; ticket de implementação pequeno em andamento |
| general | OpenCode Go / mimo-v2.6-flash | 1 | 9,5 | Baixa (amostra 1) — tickets pequenos e aditivos OK |
| explore | Nvidia / z-ai-glm-5.3-flash | 1 | 9,5 | Baixa (amostra 1) |
| explore | Google / gemini-helium | 0 (timeout ×2) | — | Desclassificado: sonda de pacing sem resposta após cobrança + ultimato; sessão finalizada pelo gerente às 20:18. |
| explore | Google / gemini-3.8-flash | 0 (timeout ×2) | — | Desclassificado: sonda NetInfo sem resposta após cobrança + ultimato; sessão finalizada pelo gerente às 20:18. |
| general | Nvidia / z-ai-glm-5.3-flash | 0 (timeout ×2) | — | Desclassificado: fix do terminal sem resposta após cobrança + ultimato; sessão finalizada às 20:18, ticket reatribuído ao DeepSeek. |
| explore | OpenCode Go / deepseek-v4.1-flash | 12 | 10,0 | Média (amostra 12) |
| general | Nvidia / qwen4-35b-a3b | 10 | 9,5 | Média (amostra 10) |
| general | OpenCode Go / qwen3.8-flash | 1 | 10,0 | Baixa (amostra 1) |
| general | OpenCode Go / kimi-k3.2-flash | 15 | 9,7 | Média (amostra 15) |
| explore | OpenCode Go / kimi-k3.2-flash | 4 | 10,0 | Média (amostra 4) |

## Timeouts e desclassificação (monitoramento do gerente)

O gerente monitora o tempo de resposta de cada agente (servidor/modelo) a
cada interação e a cada entrega. Timeout de servidor conta para o combo
modelo+servidor, mesmo sem culpa do conteúdo.

| Agente (servidor/modelo) | Ticket | O que houve | Strikes |
|---|---|---|---:|
| kimi-k3.1-pro (Nvidia) | #13 terminal | Sem resposta/timeout de servidor; sessão interrompida pelo gerente; 0 edições entregues; ticket reatribuído ao DeepSeek | 1 — suspenso |
| minimax-m3.1-flash (Nvidia) | Sonda loader .txe (catálogo) | Timeout esperando headers de resposta; 0 entrega; sonda reatribuída à Mimo/OpenCode Go | 1 — suspenso (reteste só com ticket P curto) |
| gemini-helium (Google) | Sonda pacing txserver (catálogo) | Cobrada ~20:01, ultimato ~20:16; sem resposta — sessão FINALIZADA pelo gerente às 20:18 a pedido do usuário (atraso travando o projeto); sonda descartada | 2 — desclassificado |
| gemini-3.8-flash (Google) | Sonda NetInfo syscall 120 (catálogo) | Cobrada ~20:01, ultimato ~20:16; sem resposta — sessão FINALIZADA pelo gerente às 20:18 a pedido do usuário; sonda descartada | 2 — desclassificado |
| z-ai-glm-5.3-flash (Nvidia) | Fix help/guards/uptime terminal | Último sinal (edição) 20:04:50, ultimato ~20:16; sem resposta — sessão FINALIZADA pelo gerente às 20:18 a pedido do usuário; edição parcial conferida na árvore e ticket reatribuído ao DeepSeek | 2 — desclassificado |
| gemini-3.8-flash (Google, general) | Wave .txe Terminal+GPUTest | Sessão `ses_d36e776faffe…` criada 19:35:58, busy sem idle/entrega; localizada no DB do OpenCode e FINALIZADA às 20:31 a pedido do usuário (~55 min sem resposta); nenhuma edição parcial na árvore (git limpo); ticket já estava reatribuído à Qwen4/Nvidia | 1 — suspenso (2º timeout desclassifica; combo explore do mesmo modelo já desclassificado) |
| gemini-flash-latest (Google) | Sonda NetInfo syscall 120 | Delegada 20:23 de 30/dez, cobrada 20:28; seguiu busy ~10h sem idle/entrega (DB); sessão FINALIZADA na manhã de 31/dez | 2 — desclassificado |
| nemotron-3-ultra-550b (Nvidia) | Fatia 1 flexbox (TF-HTML) | Travando repetidamente na implementação (sessão ocupada sem concluir, crate quebrado no WIP); sessão FINALIZADA e ticket PASSADO à Crux Alpha Free a pedido do usuário em 31/dez 12:03. SUSPENSÃO LEVANTADA depois, a pedido do usuário: volta ao pool nas mesmas funções fortes (auditorias/specs explore e implementações pequenas escopadas com build verde obrigatório, nunca deixando a árvore quebrada ao pausar) | 1 — suspenso só p/ implementação grande solo; reteste P p/ voltar a general ampla |
| nemotron-3.5-bolt-e4b (Nvidia) | Sonda mínima syscall present | Delegada 20:29 de 30/dez; busy ~10h sem idle/entrega (DB); sessão FINALIZADA na manhã de 31/dez; gratuita NÃO comprovada | 1 — suspenso (reteste P) |
| step-5-preview (Nvidia) | Sonda mínima magic .txe | Delegada 20:29 de 30/dez; busy ~10h sem idle/entrega (DB); sessão FINALIZADA na manhã de 31/dez; gratuita NÃO comprovada | 1 — suspenso (reteste P) |
| gemini-pro-latest (Google) | Sonda mínima DOCK_RESERVE_PX | Delegada 20:29 de 30/dez; busy ~10h sem idle/entrega (DB); sessão FINALIZADA na manhã de 31/dez; gratuita NÃO comprovada | 1 — suspenso (reteste P) |

Regras:

- **Regra dos 5 minutos (decisão do usuário, 20:16):** nenhum agente
  passa de **5 min sem resposta** a um ping/cobrança do gerente. O
  agente encerra a rodada com entrega (ou parcial honesta + bloqueio
  concreto) dentro de 5 min do ping; silêncio além disso = timeout
  imediato (strike), sem esperar a janela do porte.
- **Janela esperada por porte:** P ≤ ~20 min, M ≤ ~45 min, G com
  relatório parcial no meio. Sem entrega nem relatório no prazo, o
  gerente cobra (ping com pedido de entrega parcial imediata).
- **1º timeout** (sem resposta após a cobrança ou erro de timeout do
  servidor): strike registrado aqui; o agente fica **suspenso** — só
  recebe tickets P (ou leitura), curtos e monitorados, como reteste.
- **2º timeout:** **desclassificado do projeto** — sai do pool de
  delegação; só volta com reteste explícito aprovado pelo gerente.
- Ticket de agente suspenso/desclassificado é **reatribuído na hora**
  a outro servidor, depois de o gerente conferir a árvore (integra ou
  descarta edição parcial, nunca duplica trabalho às cegas).

## Força-tarefa JS (ativa)

Objetivo do usuário: melhorar continuamente o motor JS (`user/rust/web/src/js.rs`)
rumo a rodar páginas modernas (começando pelo login/home do Google). Frentes:

- **Implementação (dona exclusiva do js.rs):** Qwen4/Nvidia (general).
  Fase 1: limites de tamanho de script + floats. Próximas fases conforme o
  backlog: Promise/microtasks, fetch/XHR, expansão de DOM/eventos.
- **Auditoria do engine:** Nemotron-Ultra/Nvidia (explore) — inventário
  existe/falta + backlog P0/P1/P2.
- **Auditoria do host:** Flash-Lite-Latest/Google (explore) — integração
  main.rs, tetos de buffer/página/DOM e ciclo navigate→scripts.

Regras: um dono por arquivo; entrega conferida (diff+build+testes) antes de
integrar; ao entregar, o agente recebe a próxima fase (força-tarefa contínua);
regra dos 5 minutos vale para toda cobrança do gerente.

## Força-tarefa HTML/CSS (ativa)

Objetivo do usuário: melhorar continuamente o motor HTML/CSS do Web
(`user/rust/web/src/main.rs`) — parser, cascata CSS, layout por linhas e
registro DOM, rumo a páginas modernas legíveis (login do Google incluso).

- **Implementação (dono do main.rs):** Nemotron-Ultra/Nvidia (general).
  Primeira fatia: MAX_DOM_EL 64→256 medido (tamanho real do DomEl via
  compilador, teto de BSS novo ~64KiB, auditoria de usos que assumem 64).
- **Auditoria/backlog:** Flash-Lite-Latest/Google (explore) — inventário
  tags/propriedades × faltas, backlog P0–P2 com esforço/risco/teste.

Mesmas regras da TF-JS: um dono por arquivo (js.rs é da Qwen), entrega
conferida antes de integrar, fila contínua por fatias, regra dos 5 min.

## Memory manager do kernel (upgrade incremental aprovado)

Decisão do usuário: NÃO trocar o gerenciador inteiro; evoluir em etapas
validadas em boot: (1) PMM com free-lists por ordem sobre o bitmap
(fonte da verdade), preservando API e o fix de double-free;
(2) heap com segregação por classes de tamanho sobre o first-fit atual.
Dono: DeepSeek (kernel). Nada de boot nesse subsistema sem QEMU do
gerente entre as etapas.

## Força-tarefa do kernel — estabilidade e velocidade (ativa)

Objetivo do usuário: mais estabilidade e velocidade do kernel, em
etapas validadas em boot (nada muda duas vezes sem QEMU no meio).

- **K1 dono-por-página + release validado** (DeepSeek): metadado de
  dono por página no PMM (free barrado com dono errado), validação de
  cada entrada no walk de `vmm_release_user_pml4`, regiões de
  boot/firmware marcadas antes de qualquer rebuild.
- **K-guard stack-guarda** (Qwen4/Nvidia, 1º ticket dela em kernel):
  página-guarda/canário nas stacks de kernel e usuário via sched.rs.
- **K2 reativação segura das free-lists do PMM**: só depois do K1
  validado em boot (o dono-por-página é o pré-requisito que faltava).
- Fila seguinte: caches por-CPU (slab/heap), serial com FIFO,
  shootdown de TLB no release, paginação sob demanda.

Regra dos 5 min vale para toda cobrança. Servidor: gratuito primeiro
(Qwen testada em kernel nesta FT); DeepSeek/OpenCode Go só no PMM
crítico, com motivo registrado.

## Guia de delegação (derivado das notas)

- **Preferência de servidor (decisão do usuário):** primeiro **IAs
  gratuitas na prática** (respondem sem erro de saldo/token, fora do
  limite OpenCode Go): Nvidia/Google provados na lista de pools;
  modelo novo só entra após micro-sonda sem erro de billing. Z.AI
  fora por falta de saldo/pacote. OpenCode Go só quando muito
  necessário. Histórico: primeiro **Nvidia
  e Google** (não consomem o limite OpenCode Go); Z.AI entrou, mas os
  3 modelos testados (zai/glm-5.4, zai/glm-5.3-flash, zai/glm-5.3)
  falharam de imediato 2×: `token expired or incorrect` e, após o
  token atualizado pelo usuário, `Insufficient balance or no
  resource package` — servidor indisponível até ter saldo/pacote;
  sem nota aos modelos (erro de credencial/saldo, não de
  conteúdo/prazo). OpenCode Go só
  quando muito necessário, com o motivo registrado no ticket.
  Combos Google helium/3.8 desclassificados seguem fora; modelos
  Google novos entram por sonda P (regra dos 5 min). Pool Nvidia limpo no
  momento: qwen4-35b-a3b (general 9,5), nemotron-3-ultra (explore 9,5);
  laguna-xs só tarefas pequenas conferíveis (7,1); kimi-k3.1-pro e
  minimax suspensos por timeout; z-ai-glm-5.3 desclassificado (2×).

- **Diagnóstico, plano, checklist, levantamento de spec** → `explore`
  (OpenCode Go): 3/3 com evidência forte e bloqueios corretos.
- **Implementação escopada (P/M) com build + auditoria honesta de premissas**
  → `general` (OpenCode Go): inclui recusar premissa errada e não forçar
  asset inválido.
- **Fix pontual e bem delimitado no kernel** → `general` GLM: aprovado na
  1ª entrega; reavaliar após 3.
- **Terminal (#13), parser PSF2 (#14b), spec UHCI (E0), plano TrixieSell**:
  agentes de outros servidores em primeira entrega — delegar com escopo
  fechado, conferir diff/build linha a linha e só promover a "aprovado
  para tickets maiores" após a nota sair.

Última atualização: 30/dez/2026 (sessão de recuperação do projeto).
