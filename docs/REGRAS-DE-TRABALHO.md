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
- QEMU: matar só pelo pidfile `build/qemu/qemu.pid` + filho via
  `pgrep -P`; nunca match amplo.
- Commits pequenos e temáticos, com o diagnóstico no corpo.
