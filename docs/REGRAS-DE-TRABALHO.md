# Regras de trabalho do projeto

## Pesquisa antes de concluir (regra permanente)

Diante de qualquer comportamento não óbvio — hardware, driver,
protocolo, formato — **pesquisar na internet** e cruzar com a
**fonte primária local** antes de propor ou aplicar uma correção:

1. **Web** (busca): documentações, fóruns de kernel/driver, PRMs,
   listas de discussão (LKML, intel-gfx), código-fonte upstream.
   Perguntas modeladas no comportamento observado ("MI_FLUSH_DW
   OP_STOREDW não visível", "parser legado atrasa store-index"...).
2. **Fonte primária local** (sempre disponível neste ambiente):
   - PRM HSW: `/home/vinicius/Documentos/intel-osrc-gfx-prm-master/005_hsw_-_2013/` (vols. 02b/02c/05/06/10/11a...)
   - i915: `/home/vinicius/Documentos/linux-drivers/gpu/drm/i915/`
   - Referência viva do HW: `docs/gpu-ref/` (dumps do debugfs neste Linux)
3. Só então decidir. Hipótese sem fonte = hipótese fraca: registrar
   o que foi verificado e o que resta como incerteza.

Exemplos recentes do valor da regra:
- O "atraso de um batch" do store-index do BCS só se explicou
  cruzando o log do HW com `gen7_emit_breadcrumb_xcs` (i915 local)
  e a semântica do `set_hwsp(offset GGTT da página)`.
- A tabela de cacheability do PTE (vol. 05 do PRM) decidiu o bit
  `|0x5` vs `|1` — e o PRM manda ring UC, contra a intuição inicial.

## Outras convenções

- Imagens entregues ao HW: sempre limpas e **nunca bootadas** como
  `full-now.img` (validação em cópia). Informar o md5 antes do teste.
- QEMU: **um QEMU por vez** (nunca o meu junto com o de um subagente) —
  testes são sequenciais e coordenados pelo gerente; rodar em paralelo
  trava a imagem (write lock) e invalida o log. Matar só pelo pidfile
  `build/qemu/qemu.pid` + filho via `pgrep -P`; nunca match amplo.
- Commits pequenos e temáticos, com o diagnóstico no corpo.

## Gerente de projeto + delegação (fluxo restabelecido em 30/dez/2026)

O fluxo anterior de orquestração se perdeu junto com a pasta local;
este registro é a fonte dele daqui para frente.

- **Gerente (sessão principal):** planeja, quebra o trabalho em
  tickets com escopo fechado, delega a execução/pesquisa às IAs
  disponíveis (subagentes `explore`/`general`) — em paralelo quando
  as frentes não se sobrepõem — e **não** concentra tudo em si.
- **Subagente:** recebe objetivo, arquivos que pode/não tocar e o
  formato da entrega; devolve evidência (log, diff, teste executado),
  nunca só opinião. Presunção de fonte (regra acima) vale para ele.
- **Integração (só o gerente):** revisa o diff/log do subagente,
  valida com build/QEMU (imagem sempre em cópia, nunca a original de
  HW), commita pequeno/temático com diagnóstico no corpo e faz push.
- **Permanente:** todo estado relevante (decisões, fluxo, layout de
  imagem) fica registrado neste repo — não só na conversa/sessão.
- **Tarefas grandes divididas (decisão do usuário):** tarefa grande
  nunca vai para uma IA só. O gerente reparte em fatias paralelas
  no pool gratuito (auditorias/specs/checklists somente-leitura em
  2–4 agentes ao mesmo tempo) com **um único escritor por arquivo**
  por fase; implementação em etapas com gate do gerente (conferir
  diff+build, boot quando kernel) antes de liberar a próxima fatia.
- **Servidor preferido (decisão do usuário):** delegar primeiro para
  **IAs gratuitas na prática** — as que respondem sem erro de
  saldo/token e fora do limite do OpenCode Go (o catálogo não publica
  pricing; "grátis" é empírico: respondeu à sonda = está no pool,
  erro de saldo/token = fora até regularizar). Pool gratuito provado:
  Nvidia (qwen4-35b-a3b, nemotron-3-ultra, nemotron-3.5-lightning,
  inkling-2-small, nemotron-3-nano-omni, laguna-xs) e Google
  (gemini-flash-lite-latest, gemma-4-26b-it, gemma-4-31b-it,
  gemini-3.5-flash-lite explore) e os **contributor gratuitos do
  OpenCode Go** (`beam-contributor`, `iceman-contributor-free`) e o
  **`crux-alpha-free`** do provider `opencode` — aprovados em
  micro-sondas 10,0 sem erro; tratá-los como pool gratuito
  preferencial para sondas/auditorias e tickets pequenos escopados.
  A **Z.AI** está FORA (conta sem
  saldo/pacote em 30/dez, mesmo com o token atualizado). OpenCode Go
  (muse/deepseek/glm/haiku/kimi/qwen3.8/minimax/grok/mimo) consome o
  limite do usuário: só quando muito necessário (kernel crítico sem
  alternativa gratuita provada), registrando o motivo no ticket. OpenCode Go só quando for muito necessário (ex.:
  diagnóstico crítico de kernel sem equivalente disponível nesses
  servidores) — e o ticket registra o motivo. Combos suspensos/
  desclassificados (`docs/AVALIACAO-IAS.md`) continuam fora do pool,
  tenham o servidor que for; modelo Google/Nvidia novo entra por
  sonda P pequena com a regra dos 5 minutos.
- **Regra dos 5 minutos:** ping do gerente exige resposta (entrega ou
  parcial honesta) em ≤5 min; silêncio além disso = timeout/strike
  imediato (detalhes e strikes em `docs/AVALIACAO-IAS.md`).
