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
- **Servidor preferido (decisão do usuário):** delegar primeiro para
  **Nvidia e Google** (não consomem o limite do OpenCode Go do
  usuário; combos são por modelo+servidor — ex.: o GLM desclassificado
  era o da Nvidia, o da Z.AI/OpenCode Go é outro combo). A **Z.AI**
  entrou na preferência, mas em 30/dez os 3 modelos testados
  (glm-5.4, glm-5.3-flash, glm-5.3 via provider `zai`) falharam 2×:
  primeiro `token expired or incorrect`; após o usuário atualizar o
  token, `Insufficient balance or no resource package` — preferência
  suspensa até a conta ter saldo/pacote. OpenCode Go só quando for muito necessário (ex.:
  diagnóstico crítico de kernel sem equivalente disponível nesses
  servidores) — e o ticket registra o motivo. Combos suspensos/
  desclassificados (`docs/AVALIACAO-IAS.md`) continuam fora do pool,
  tenham o servidor que for; modelo Google/Nvidia novo entra por
  sonda P pequena com a regra dos 5 minutos.
- **Regra dos 5 minutos:** ping do gerente exige resposta (entrega ou
  parcial honesta) em ≤5 min; silêncio além disso = timeout/strike
  imediato (detalhes e strikes em `docs/AVALIACAO-IAS.md`).
