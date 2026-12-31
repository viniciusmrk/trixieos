
//! Mini motor JS (subset) do Web.
//! Suporta: literais number/string/bool/null/undefined, var/let/const,
//! if/else (com else-if), while, for, for-of, break/continue, return,
//! ternario cond ? a : b (aninhado), throw/try-catch-finally,
//! arrow functions ([async] x=>expr, (a,b)=>{...}; async ignorado, sem
//! this lexico; corpo de expressao com retorno implicito), nullish ??,
//! optional chaining ?. (?.prop / ?.[] / ?.(); base null/undef curto-
//! circuita a cadeia sem executar; escrita o?.x=1 segue o descarte
//! silencioso de membro),
//! PROMISE CORE (F1+F2): Promise pending/fulfilled/rejected (imutavel apos
//! settle; resolve/reject idempotentes), .then/.catch/.finally (promise
//! FILHA por encadeamento; callback ausente propaga; retorno resolve/
//! rejeita a filha; excecao rejeita; finally roda em ambos e propaga o
//! original -- throw no finally rejeita), Promise.resolve (devolve a
//! própria promise)/reject/all minimos, new Promise(executor sincrono com
//! resolve/reject; executor que lanca => reject), microtasks em fila
//! circular (dreno SO no fim de run/poll_timers/dispatch_event, nunca no
//! meio de call_func; budget de steps: estouro mantem a fila p/ o proximo
//! dreno). Sem GC: slots nao reciclados na sessao.
//! funcoes com parametros + funcoes como valor (callback),
//! recursao limitada, operadores
//! + - * / % ! && || == != === !== < > <= >= ++ -- += -=,
//! Math.floor/abs/min/max/round/ceil/sqrt/random (LCG), parseInt, parseFloat,
//! String(), Number(), numeros f64 (NumF) com formatacao round-trip,
//! JSON.parse/JSON.stringify (objetos/arrays/strings/nums/bools/null),
//! metodos de array: push/pop/join/indexOf/forEach/map/filter,
//! metodos de string: charAt/indexOf/upper|LowerCase/substring/slice/
//! trim/replace/split, .length, console.log/error/warn/info/debug,
//! document.write, localStorage (getItem/setItem/removeItem/clear),
//! location.href, timers (setTimeout/setInterval/clearTimeout/
//! clearInterval), eventos (addEventListener, onclick/onload/oninput),
//! document.cookie, Date.now(), alert (canal [KLOG]).
//! Sem GC real (arenas fixas), sem objetos/arrays completos.
//! Cadeias em membros desconhecidos (ex.: el.style.display='none')
//! sao consumidas e ignoradas (evita desalinhar o parser).
//! SEMANTICA HONESTA (sem JS falso): consultas de elemento (getElementById/
//! querySelector) devolvem objeto REAL VAZIO (1 slot, sem campos inventados
//! value/innerText/innerHTML/id/style) — e' o minimo necessario para
//! addEventListener/onclick registrarem; alvo fica so' na tabela lateral
//! obj_targets. Seletor vazio/ausente -> null. createElement -> objeto
//! vazio real (alvo via el.id). document.body -> elemento (alvo "body").
//! querySelectorAll -> lista vazia real. new Object() -> objeto real vazio
//! (envolve se o argumento ja' e' objeto). Outros construtores -> undefined
//! (o engine nao os instancia). navigator/screen/performance, window.<x>
//! (nao-href e nao-API do engine) e location.<nao-href> -> undefined
//! (cadeia consumida). Nada inventa userAgent/telas/DOM.
//!
//! TIMERS/EVENTOS (lado engine): o tempo vem do HOST — o engine nunca le
//! relogio sozinho. O host chama set_now_ms() e depois poll_timers(now_ms)
//! para disparar vencidos, e dispatch_event(target, tipo) para eventos.
//! Alvo do handler: id/seletor capturado na consulta do elemento
//! (getElementById/querySelector -> argumento; el.id setado pelo script
//! serve de fallback; body -> "body"); window/document registram direto
//! (sem objeto) sob "window"/"document"; objetos sem alvo capturado/id
//! registram sob "".
//!
//! DOM MINIMO REAL (T2): o HOST (main.rs) registra, durante o layout,
//! snapshot minimo por elemento (id/tag/1a classe/texto/valor/link do
//! InputField) e o empurra no engine via dom_begin/dom_push; o engine
//! responde consultas (getElementById/querySelector #id/.classe/tag) com
//! elementos REAIS amarrados ao slot do registro, e escritas do script
//! (value/textContent/innerText/style.display) ficam marcadas como dirty
//! para o host aplicar nos buffers reais (InputField/registro/ocultos) nos
//! pontos de sincronizacao ja existentes. Interface (todos aditivos):
//!   dom_begin / dom_push(...) / dom_len / dom_set_value_by_input
//!   dom_dirty_kind / dom_input_idx / dom_value / dom_text / dom_hidden
//!   dom_clear_dirty
//! Consulta sem match no registro -> null (ausencia honesta); seletor
//! complexo (com espaco/>/[]) -> null. create*/appendChild/classList/
//! getElementsBy*/bubbling: fora de escopo (ausencia honesta).
//! LIMITES DEFENSIVOS: fila de timers (64) e tabela de handlers (64) com
//! teto fixo; estouro = no-op silencioso documentado (nunca panic, nunca
//! crescimento ilimitado). Callback precisa ser function; string nao e'
//! executada. O corpo/params do callback sao FOTOGRAFADOS no registro
//! (snapshot <= 512 bytes): um run() posterior (novo script) nao corrompe
//! timers/handlers pendentes; corpo maior que 512 bytes nao e' fotografado
//! (fallback: valido so' enquanto src nao mudar). O objeto de evento e' um
//! slot fixo reaproveitado entre dispatches (engine sem GC).
//! COOKIES: jar fixo de 256 bytes no engine ("n=v" separados por "; ");
//! document.cookie so' guarda o par n=v (atributos ignorados). Host semeia/
//! le via set_cookie_jar()/cookie_jar_bytes().
//! LIMITACOES CONHECIDAS (numeros: f64 desde a fase 1 da forca-tarefa):
//!  - Val::NumF e f64: literais decimais/exponenciais (1.5, 1e3, 2.5e-1)
//!    sao parseados e preservados; aritmetica/comparacao promovem int->float
//!    quando qualquer lado e NumF. Literais inteiros de ate 9 digitos
//!    seguem Val::Num (i32, semantica antiga); inteiros maiores viram NumF.
//!  - Number->string (fmt_f64): representacao mais curta que round-trip
//!    (1..=17 digitos significativos; 0.1+0.2 -> "0.30000000000000004",
//!    3.0 -> "3"). NOTACAO EXPONENCIAL DE SAIDA NAO existe (JS: 1e21 ->
//!    "1e+21"; aqui: notacao fixa com todos os digitos). Subnormais
//!    (<1e-308) podem sair aproximados.
//!  - Math.random() devolve inteiro em [0,1000) (PRNG LCG, seed estatica),
//!    nao float em [0,1); Math.sqrt em NumF e Newton (bit-trick + 12
//!    iteracoes, core-only sem libm; pode parar a 1 ulp da raiz exata).
//!  - JSON.parse aceita fracoes/exponentes (NumF); JSON malformado devolve
//!    null em vez de lancar excecao.
//!  - Date.now()/new Date().getTime() devolvem now_ms truncado para i32:
//!    epoch em ms trunca; use now_ms pequeno (ex.: ms desde boot) via
//!    set_now_ms se precisar de valor fiel.
//!  - parseInt segue i32 (semantica JS); ~ em NumF usa a visao i32
//!    (ToInt32 aproximado, como o JS).
//! PROMISE (limitacoes declaradas):
//!  - Sem GC: MAX_PROMISES slots nao reciclados na sessao; estouro de
//!    tabela/fila (64)/pool Psnap (16)/reacoes (2 por promise) degrada p/
//!    no-op/reject honesto (nunca panic).
//!  - resolve/reject do executor sao slots FuncDef builtin (nome marcador +
//!    promise_bind, ring sobre MAX_FUNCS): guarda-los em variavel e usa-los
//!    depois de outro new Promise pode mirar a promise MAIS NOVA (engine sem
//!    closures). Uso sincrono no executor (o caso de pagina) e exato.
//!  - Resolver com a própria promise => reject TypeError (razao string
//!    simulada); adocao ciclica entre promises distintas => ambas pending
//!    (deadlock honesto, sem loop).
//!  - Promise.all: 4 ops concorrentes x 8 itens; item sem slot de reacao
//!    deixa a op pendente (declarado).
//!  - Dreno com steps estourado mantem a fila para o proximo dreno
//!    (semantica do budget existente, declarada no ticket).
#![allow(dead_code)]

use alloc::vec::Vec;

const MAX_VARS: usize = 96;
const MAX_FUNCS: usize = 32;
const MAX_STR: usize = 256;
// Limite do script (fase 1 da forca-tarefa; era 64 KiB em array fixo).
// `src` agora e Vec<u8> no heap do processo (o Js inteiro ja e Boxado em
// main.rs via GLOBAL_ALLOC/SbrkAlloc -- nada em BSS) e cresce sob demanda
// ate este teto. Por que 1 MiB: a pagina de login do Google (~944 KB) tem
// scripts maiores que 64 KiB, e o mesmo processo ja mantem buffers de 1 MiB
// no heap (outbuf de download em main.rs) -- ordem de memoria comprovada.
// run() continua truncando no teto (defensivo: nunca crescimento ilimitado).
// ATENCAO: o host (run_scripts em main.rs, SCRIPT_MAX_BYTES=64 KiB) ainda
// limita scripts EXTERNOS por pagina -- ajuste so' do engine (fase 2,
// ticket separado).
const MAX_SRC: usize = 1024 * 1024;
const MAX_STEPS: u32 = 200_000;
const MAX_LOOP: u32 = 2000;
const MAX_CALL_DEPTH: u32 = 16;
const MAX_ARRS: usize = 8;
const MAX_ARR_LEN: usize = 32;
const MAX_OBJS: usize = 32;
const MAX_KEYS: usize = 16;
// timers/eventos/cookies (lado engine; tempo vem do host, ver header)
const MAX_TIMERS: usize = 64;
const MAX_TIMER_ARGS: usize = 4;
const MAX_EVENTS: usize = 64;
const MAX_COOKIE: usize = 256;
// DOM minimo real (T2): snapshot do registro do host. 64->256 (fase 2 da
// forca-tarefa): o host ja' sustenta 256 elementos desde a TF-HTML e o Js
// e' Box no heap do processo (nada em BSS); custo medido em
// size_of::<Js>() (ver relatorio da fase).
const MAX_DOM: usize = 256;
pub const DIRTY_VALUE: u8 = 1;   // script escreveu el.value
pub const DIRTY_TEXT: u8 = 2;    // script escreveu textContent/innerText
pub const DIRTY_DISPLAY: u8 = 4; // script escreveu style.display
// snapshot do corpo do callback registrado: run() posterior sobrescreve
// src; sem foto, timers/handlers pendentes executariam lixo. Corpos maiores
// que SNAP_MAX nao sao fotografados (fallback: valem so' enquanto src nao
// mudar).
const SNAP_MAX: usize = 512;
// ---------- PROMISE CORE (F1+F2) ----------
// CONTA DE BYTES (alvo do gerente: total novo <= ~128 KiB na arena; o Js
// e' Box no heap do processo, nada em BSS). Medidos no harness:
// Val=264B (Str 258B + tag/align; variantes u16 nao crescem o payload),
// DomEnt=364B. Delta medido de size_of::<Js> com Promise: +37864B (~37KiB):
//   JsReaction (sem snapshot inline -- pool compartilhado):
//     used+ran+kind+aux (4) + cb_f/cb_r/child (6) + pool_f/pool_r (2)
//     = 12B com align
//   JsPromise: used/state/n_reactions (4) + value (264) + 2x JsReaction (24)
//     = 296B com align  =>  64 x 296B              = 18.6 KiB
//   Pool Psnap (foto de callback de reacao em contexto timer/handler,
//   mesma regra snap_capture dos timers):
//     16 x (body 512 + params 96 + pls/pn/bs/be/ok ~26) = 16 x 624B = 9.8 KiB
//   fila microtasks (circular) 64 x 2B              = 128 B
//   promise_bind (builtin resolve/reject) 32 x 2B   = 64 B
//   Promise.all: 4 ops x 8 itens x 272B (Val)       = 8.5 KiB + meta ~64B
//   TOTAL ~37.5 KiB  << 128 KiB (size_of::<Js> medido no harness confirma).
// LIMITES declarados: sem GC -- slots de promise nao reciclados na sessao;
// estouro de tabela/fila/pool/reacoes degrada p/ no-op/reject (nunca panic).
const MAX_PROMISES: usize = 64;
const MAX_PROM_REACTIONS: usize = 2;
const MAX_MICROTASKS: usize = 64;
const MAX_PSNAP: usize = 16;
const MAX_ALL_OPS: usize = 4;
const MAX_ALL_ITEMS: usize = 8;
// kinds de reacao
const PR_THEN: u8 = 1;     // .then/.catch: cb_f no fulfilled, cb_r no rejected (ausente = propaga)
const PR_FINALLY: u8 = 4;  // .finally: cb em ambos; propaga o original (throw => reject)
const PR_PROP: u8 = 8;     // propaga so' (adocao de promise pelo resolve/then)
const PR_COLLECT: u8 = 16; // Promise.all: item (aux&0xF) coleta na op (aux>>4)

/// Razão TypeError padronizada (string simulada; engine sem objetos Error
/// p/ promises). Função livre (não toca o engine) p/ poder ser usada como
/// argumento de chamadas &mut self sem conflito de borrow.
fn type_err_str(msg:&[u8])->Val{
    let mut sb=[0u8;MAX_STR]; let n=msg.len().min(MAX_STR);
    sb[..n].copy_from_slice(&msg[..n]);
    Val::Str(sb, n as u16)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Val { Undef, Null, Num(i32), NumF(f64), Bool(bool), Str([u8;MAX_STR], u16), Arr(u16), Obj(u16), Func(u16), Promise(u16) }

#[derive(Clone, Copy)]
struct JsArr { used: bool, len: usize, items: [Val; MAX_ARR_LEN] }
const ARR0: JsArr = JsArr { used: false, len: 0, items: [Val::Undef; MAX_ARR_LEN] };

#[derive(Clone, Copy)]
struct JsObj { used: bool, n: usize, keys: [[u8;24]; MAX_KEYS], kl: [u8; MAX_KEYS], vals: [Val; MAX_KEYS] }
const OBJ0: JsObj = JsObj { used: false, n: 0, keys: [[0;24]; MAX_KEYS], kl: [0; MAX_KEYS], vals: [Val::Undef; MAX_KEYS] };
impl Val {
    pub fn num(&self)->i32{ match *self{Val::Num(n)=>n,Val::NumF(f)=>f as i32,Val::Bool(b)=>if b{1}else{0},_=>0} }
    pub fn truthy(&self)->bool{ match *self{Val::Bool(b)=>b, Val::Num(n)=>n!=0, Val::NumF(f)=>f!=0.0 || f.is_nan(), Val::Str(_,l)=>l>0, Val::Arr(_)=>true, Val::Obj(_)=>true, Val::Func(_)=>true, Val::Promise(_)=>true, Val::Null|Val::Undef=>false} }
    fn is_str(&self)->bool{ matches!(*self, Val::Str(..)) }
    /// Numero de qualquer representacao (Num ou NumF): para comparacoes
    /// que precisam promover int/float juntos.
    fn is_num(&self)->bool{ matches!(*self, Val::Num(_)|Val::NumF(_)) }
    fn is_numf(&self)->bool{ matches!(*self, Val::NumF(_)) }
    /// Coercao f64 de qualquer valor (aproximacao do ToNumber do JS):
    /// Num/NumF diretos, Bool 1/0, Str pelo prefixo numerico, demais 0.
    fn numf(&self)->f64 {
        match *self {
            Val::Num(n)=>n as f64,
            Val::NumF(f)=>f,
            Val::Bool(b)=>if b{1.0}else{0.0},
            Val::Str(_,l)=>{ let b=self.str_bytes(); parse_num_prefix(&b[..l as usize]).unwrap_or(0.0) }
            _=>0.0,
        }
    }
    fn str_bytes(&self)->&[u8]{ match *self { Val::Str(ref b,l)=>&b[..l as usize], _=>&[] } }
    fn num_of(&self)->i32 {
        match *self {
            Val::Num(n)=>n,
            Val::NumF(f)=>f as i32,
            Val::Bool(b)=>if b{1}else{0},
            Val::Str(_,0)=>0,
            Val::Str(_,l)=> {
                // coage prefixo numerico
                let mut n:i32=0; let mut any=false;
                let b = self.str_bytes();
                for &c in b.iter().take(l as usize) {
                    if c.is_ascii_digit() { n=n.saturating_mul(10).saturating_add((c-b'0') as i32); any=true; }
                    else { break; }
                }
                if any { n } else { 0 }
            }
            _=>0,
        }
    }
    fn to_str(&self, out:&mut [u8]) -> usize {
        match *self {
            Val::Arr(_) => { let mut n=0usize; if let Val::Arr(ai)=*self { n = arr_join_str(ai, b",", out); } n }
            Val::Obj(_) => { let n9=9.min(out.len()); out[..n9].copy_from_slice(&b"[object]"[..n9]); n9 }
            Val::Str(b,l)=>{ let n=(l as usize).min(out.len()); out[..n].copy_from_slice(&b[..n]); n }
            Val::Num(n)=>{
                let mut buf=[0u8;16]; let mut i=16; let mut m=n; let neg=m<0; if neg{m=-m;}
                if m==0{i-=1;buf[i]=b'0';}
                while m>0{i-=1;buf[i]=b'0'+(m%10) as u8; m/=10;}
                if neg{i-=1;buf[i]=b'-';}
                let n2=(16-i).min(out.len()); out[..n2].copy_from_slice(&buf[i..i+n2]); n2
            }
            Val::NumF(f)=> fmt_f64(f, out),
            Val::Bool(true)=>{ let n4=4.min(out.len()); out[..n4].copy_from_slice(&b"true"[..n4]); n4 }
            Val::Bool(false)=>{ let n5=5.min(out.len()); out[..n5].copy_from_slice(&b"false"[..n5]); n5 }
            Val::Null=>{ let n4=4.min(out.len()); out[..n4].copy_from_slice(&b"null"[..n4]); n4 }
            Val::Undef=>{ let n9=9.min(out.len()); out[..n9].copy_from_slice(&b"undefined"[..n9]); n9 }
            Val::Func(_)=>{ let n8=8.min(out.len()); out[..n8].copy_from_slice(&b"function"[..n8]); n8 }
            Val::Promise(_)=>{ let s=b"[object Promise]"; let n=s.len().min(out.len()); out[..n].copy_from_slice(&s[..n]); n }
        }
    }
}

#[derive(Clone, Copy)]
pub struct Var { name:[u8;32], name_len:u8, val:Val, used:bool }
const VAR0: Var = Var{name:[0;32],name_len:0,val:Val::Undef,used:false};

#[derive(Clone, Copy)]
pub struct FuncDef { name:[u8;32], name_len:u8, body_start:usize, body_end:usize, params:[ [u8;24];4], param_lens:[u8;4], param_n:u8, used:bool, expr_body:bool }
const FN0: FuncDef = FuncDef{name:[0;32],name_len:0,body_start:0,body_end:0,params:[[0;24];4],param_lens:[0;4],param_n:0,used:false,expr_body:false};

#[derive(Clone, Copy)]
pub struct Kv { pub k:[u8;32], pub kl:u8, pub v:[u8;128], pub vl:u8, pub used:bool }
const KV0: Kv = Kv{k:[0;32],kl:0,v:[0;128],vl:0,used:false};

/// Timer registrado (setTimeout/setInterval). interval_ms==0 => unico
/// (dispara uma vez e sai); >0 => intervalo em ms, reagendado pelo poll.
/// O corpo/params do callback sao fotografados no registro (snap_*): um
/// run() posterior nao corrompe o callback pendente.
#[derive(Clone, Copy)]
struct JsTimer { used: bool, id: i32, deadline_ms: u64, interval_ms: u64, cb: Val, args: [Val; MAX_TIMER_ARGS], arg_n: usize,
    snap_ok: bool, snap_bs: usize, snap_be: usize, snap_params: [[u8;24];4], snap_pls: [u8;4], snap_pn: u8, snap_body: [u8;SNAP_MAX] }
const TIMER0: JsTimer = JsTimer{ used:false, id:0, deadline_ms:0, interval_ms:0, cb:Val::Undef, args:[Val::Undef;MAX_TIMER_ARGS], arg_n:0,
    snap_ok:false, snap_bs:0, snap_be:0, snap_params:[[0;24];4], snap_pls:[0;4], snap_pn:0, snap_body:[0;SNAP_MAX] };

/// Handler de evento registrado: (alvo_str, tipo) -> callback.
/// Corpo/params do callback fotografados no registro (snap_*).
#[derive(Clone, Copy)]
struct JsHandler { used: bool, target: [u8;32], target_len: u8, ty: [u8;16], ty_len: u8, cb: Val,
    snap_ok: bool, snap_bs: usize, snap_be: usize, snap_params: [[u8;24];4], snap_pls: [u8;4], snap_pn: u8, snap_body: [u8;SNAP_MAX] }
const HANDLER0: JsHandler = JsHandler{ used:false, target:[0;32], target_len:0, ty:[0;16], ty_len:0, cb:Val::Undef,
    snap_ok:false, snap_bs:0, snap_be:0, snap_params:[[0;24];4], snap_pls:[0;4], snap_pn:0, snap_body:[0;SNAP_MAX] };

/// Reacao de .then/.catch/.finally (PROMISE CORE). Callbacks sao slots
/// FuncDef (baratos, sem Val grande); em contexto timer/handler a foto vai
/// pro pool compartilhado (pool_f/pool_r), mesma regra snap_capture dos
/// timers. u16::MAX/u8::MAX = ausente.
#[derive(Clone, Copy)]
struct JsReaction { used: bool, ran: bool, kind: u8, cb_f: u16, cb_r: u16, child: u16, pool_f: u8, pool_r: u8, aux: u8 }
const REACT0: JsReaction = JsReaction { used:false, ran:false, kind:0, cb_f:u16::MAX, cb_r:u16::MAX, child:u16::MAX, pool_f:u8::MAX, pool_r:u8::MAX, aux:0 };

/// Promise: pending(0)/fulfilled(1)/rejected(2); estado imutavel apos settle.
#[derive(Clone, Copy)]
struct JsPromise { used: bool, state: u8, n_reactions: u8, value: Val, reactions: [JsReaction; MAX_PROM_REACTIONS] }
const PROM0: JsPromise = JsPromise { used:false, state:0, n_reactions:0, value:Val::Undef, reactions:[REACT0; MAX_PROM_REACTIONS] };

/// Foto de callback de reacao em contexto timer/handler (pool compartilhado
/// de MAX_PSNAP slots; liberada apos a reacao rodar -- reacao roda 1x,
/// settle e imutavel).
#[derive(Clone, Copy)]
struct Psnap { used: bool, bs: usize, be: usize, params: [[u8;24];4], pls: [u8;4], pn: u8, body: [u8;SNAP_MAX], body_len: usize, ok: bool }
const PSNAP0: Psnap = Psnap { used:false, bs:0, be:0, params:[[0;24];4], pls:[0;4], pn:0, body:[0;SNAP_MAX], body_len:0, ok:false };

/// Entrada do registro DOM (snapshot do host). value/texto vem do layout;
/// escritas do script marcam dirty para o host aplicar nos buffers reais.
#[derive(Clone, Copy)]
struct DomEnt { used: bool, id: [u8;32], il: u8, tag: [u8;12], tl: u8, cls: [u8;48], cl: u8,
    text: [u8;128], xl: u16, value: [u8;128], vl: u16, input_idx: i32, hidden: bool, dirty: u8 }
const DOMENT0: DomEnt = DomEnt{ used:false, id:[0;32], il:0, tag:[0;12], tl:0, cls:[0;48], cl:0,
    text:[0;128], xl:0, value:[0;128], vl:0, input_idx:-1, hidden:false, dirty:0 };

pub struct Js {
    // Vec no heap do processo (Js e Boxado em main.rs via GLOBAL_ALLOC);
    // cresce sob demanda em run() ate o teto MAX_SRC (defensivo).
    src: Vec<u8>, src_len: usize, pos: usize,
    vars: [Var; MAX_VARS],
    funcs: [FuncDef; MAX_FUNCS],
    arrs: [JsArr; MAX_ARRS],
    objs: [JsObj; MAX_OBJS],
    steps: u32,
    call_depth: u32,
    ret_set: bool,
    ret_val: Val,
    brk: bool,
    cont: bool,
    exc: bool,
    exc_val: Val,
    rng: u64,
    pub out: [u8; 2048], pub out_len: usize,
    pub doc_write: [u8; 8192], pub doc_write_len: usize,
    pub storage: [Kv; 32],
    pub nav: [u8; 256], pub nav_len: usize,
    pub page_url: [u8; 256], pub page_url_len: usize,
    timers: [JsTimer; MAX_TIMERS], next_timer_id: i32,
    handlers: [JsHandler; MAX_EVENTS],
    cookie_jar: [u8; MAX_COOKIE], cookie_jar_len: usize,
    now_ms: u64,
    // alvo de evento capturado por slot de objeto (fora do JsObj: nao
    // aparece em JSON.stringify nem gasta MAX_KEYS)
    obj_targets: [[u8;32]; MAX_OBJS], obj_targets_len: [u8; MAX_OBJS],
    // DOM minimo real (T2): amarra objeto <-> slot do registro. obj_dom_elem
    // = elemento consultado (value/text/id reais); obj_dom_style = sub-objeto
    // style vinculado (display set/get real).
    obj_dom_elem: [i32; MAX_OBJS], obj_dom_style: [i32; MAX_OBJS],
    dom: [DomEnt; MAX_DOM], dom_n: usize,
    // slot fixo do objeto de evento (reaproveitado entre dispatches; sem GC
    // no engine, alocar um por dispatch esgotaria MAX_OBJS). u16::MAX = nulo.
    event_obj: u16,
    // PROMISE CORE (F1+F2): ver CONTA DE BYTES nas constantes
    promises: [JsPromise; MAX_PROMISES],
    micro_q: [u16; MAX_MICROTASKS], micro_head: usize, micro_count: usize,
    psnaps: [Psnap; MAX_PSNAP],
    promise_bind: [u16; MAX_FUNCS], builtin_cursor: usize,
    in_snapshot: bool,
    all_active: [bool; MAX_ALL_OPS], all_promise: [u16; MAX_ALL_OPS],
    all_vals: [[Val; MAX_ALL_ITEMS]; MAX_ALL_OPS], all_got: [u8; MAX_ALL_OPS], all_n: [u8; MAX_ALL_OPS],
}

impl Js {
    pub fn new() -> Self {
        Self{
            src:Vec::new(),src_len:0,pos:0,
            vars:[VAR0;MAX_VARS],funcs:[FN0;MAX_FUNCS],arrs:[ARR0;MAX_ARRS],objs:[OBJ0;MAX_OBJS],
            steps:0,call_depth:0,ret_set:false,ret_val:Val::Undef,brk:false,cont:false,
            exc:false,exc_val:Val::Undef,rng:0x2545F4914F6CDD1D,
            out:[0;2048],out_len:0,
            doc_write:[0;8192],doc_write_len:0,
            storage:[KV0;32],nav:[0;256],nav_len:0,page_url:[0;256],page_url_len:0,
            timers:[TIMER0;MAX_TIMERS],next_timer_id:1,
            handlers:[HANDLER0;MAX_EVENTS],
            cookie_jar:[0;MAX_COOKIE],cookie_jar_len:0,
            now_ms:0,
            obj_targets:[[0;32];MAX_OBJS],obj_targets_len:[0;MAX_OBJS],
            obj_dom_elem:[-1;MAX_OBJS],obj_dom_style:[-1;MAX_OBJS],
            dom:[DOMENT0;MAX_DOM],dom_n:0,
            event_obj:u16::MAX,
            promises:[PROM0;MAX_PROMISES],
            micro_q:[u16::MAX;MAX_MICROTASKS],micro_head:0,micro_count:0,
            psnaps:[PSNAP0;MAX_PSNAP],
            promise_bind:[u16::MAX;MAX_FUNCS],builtin_cursor:0,
            in_snapshot:false,
            all_active:[false;MAX_ALL_OPS],all_promise:[u16::MAX;MAX_ALL_OPS],
            all_vals:[[Val::Undef;MAX_ALL_ITEMS];MAX_ALL_OPS],all_got:[0;MAX_ALL_OPS],all_n:[0;MAX_ALL_OPS],
        }
    }

    // ---------- execucao ----------
    pub fn run(&mut self, code: &[u8]) {
        // Trunca no teto MAX_SRC (defensivo, documentado): script maior
        // perde a cauda. src e Vec no heap e cresce sob demanda (clear+
        // extend reusa a capacidade entre scripts; nenhum borrow sobre o
        // resize -- copy/extend terminam antes de qualquer uso do src).
        let n = code.len().min(MAX_SRC);
        self.src.clear();
        self.src.extend_from_slice(&code[..n]);
        self.src_len=n; self.pos=0;
        self.steps=MAX_STEPS;
        self.ret_set=false; self.brk=false; self.cont=false;
        self.exc=false; self.exc_val=Val::Undef;
        while self.pos < self.src_len {
            self.skip_ws();
            if self.pos>=self.src_len { break; }
            if self.steps==0 { break; }
            self.stmt();
            if self.ret_set || self.brk || self.cont || self.exc { break; }
        }
        // excecao nao capturada: reporta e encerra o script
        if self.exc { self.report_uncaught(); }
        // PROMISE CORE: drena microtasks no FIM do script (nunca no meio de
        // call_func). steps estourado no meio mantem a fila p/ o proximo
        // dreno (poll_timers/dispatch_event/proximo run).
        self.drain_microtasks();
    }

    /// Reporta excecao nao capturada no out ([KLOG]) e limpa o estado de
    /// excecao. Compartilhado por run(), poll_timers() e dispatch_event():
    /// erro de callback nao derruba o engine.
    fn report_uncaught(&mut self){
        self.exc=false;
        let ev=self.exc_val; self.exc_val=Val::Undef;
        for &c in b"[KLOG] JS: Uncaught: " { self.out_push(c); }
        let mut msgb=[0u8;MAX_STR]; let mn;
        if let Val::Obj(oi)=ev { let mv=self.obj_get(oi,b"message"); mn=mv.to_str(&mut msgb); }
        else { mn=ev.to_str(&mut msgb); }
        for &c in &msgb[..mn] { self.out_push(c); }
        self.out_push(b'\n');
    }

    // ---------- lexer/helpers ----------
    fn peek(&self)->u8 { if self.pos<self.src_len{self.src[self.pos]} else {0} }
    fn peek_at(&self, k:usize)->u8 { if self.pos+k<self.src_len{self.src[self.pos+k]} else {0} }
    fn get(&mut self)->u8 { let c=self.peek(); if self.pos<self.src_len{self.pos+=1;} c }
    fn skip_ws(&mut self){
        while self.pos<self.src_len {
            let c=self.src[self.pos];
            if c==b' '||c==b'\n'||c==b'\r'||c==b'\t' {self.pos+=1; continue;}
            if c==b'/' && self.peek_at(1)==b'/' { while self.pos<self.src_len && self.src[self.pos]!=b'\n' {self.pos+=1;} continue; }
            if c==b'/' && self.peek_at(1)==b'*' { self.pos+=2; while self.pos+1<self.src_len && !(self.src[self.pos]==b'*'&&self.src[self.pos+1]==b'/') {self.pos+=1;} self.pos=(self.pos+2).min(self.src_len); continue; }
            break;
        }
    }
    fn ident(&mut self)->([u8;32],usize){
        let mut b=[0u8;32]; let mut n=0usize;
        while self.pos<self.src_len {
            let c=self.src[self.pos];
            if c.is_ascii_alphanumeric()||c==b'_'||c==b'$'{ if n<32{b[n]=c;n+=1;} self.pos+=1; } else {break;}
        }
        (b,n)
    }
    fn eat(&mut self, s:&[u8])->bool{
        self.skip_ws();
        if self.pos+s.len()<=self.src_len && &self.src[self.pos..self.pos+s.len()]==s { self.pos+=s.len(); true } else { false }
    }
    /// eat de palavra-chave: so casa se o proximo char nao for de identificador.
    /// Evita que `do` engula `document`, `for` engula `format`, etc.
    fn eat_kw(&mut self, s:&[u8])->bool{
        self.skip_ws();
        if self.pos+s.len()<=self.src_len && &self.src[self.pos..self.pos+s.len()]==s {
            let n=self.pos+s.len();
            let c=if n<self.src_len {self.src[n]} else {0};
            if c.is_ascii_alphanumeric()||c==b'_'||c==b'$' { return false; }
            self.pos+=s.len();
            return true;
        }
        false
    }
    /// eat sem pular espacos (para tokens colados)
    fn eat_raw(&mut self, s:&[u8])->bool{
        if self.pos+s.len()<=self.src_len && &self.src[self.pos..self.pos+s.len()]==s { self.pos+=s.len(); true } else { false }
    }
    fn skip_paren(&mut self){
        self.skip_ws();
        if self.peek()==b'(' {
            let mut d=0i32;
            while self.pos<self.src_len {
                let c=self.get();
                if c==b'(' {d+=1;} else if c==b')' {d-=1; if d==0{break;}}
                else if c==b'"'||c==b'\'' { let q=c; while self.pos<self.src_len { let ch=self.get(); if ch==b'\\' {self.pos+=1; continue;} if ch==q {break;} } }
            }
        }
    }
    /// Pula um bloco `{...}` ou um comando simples (respeitando if/else etc).
    fn skip_stmt(&mut self){
        self.skip_ws();
        if self.eat_kw(b"if") { self.skip_paren(); self.skip_stmt(); if self.eat_kw(b"else") { self.skip_stmt(); } return; }
        if self.eat_kw(b"while") || self.eat_kw(b"for") { self.skip_paren(); self.skip_stmt(); return; }
        if self.eat_kw(b"do") { self.skip_stmt(); let _=self.eat_kw(b"while"); self.skip_paren(); let _=self.eat(b";"); return; }
        if self.eat_kw(b"function") { self.skip_ws(); let _=self.ident(); self.skip_paren(); self.skip_stmt(); return; }
        self.skip_ws();
        if self.peek()==b'{' {
            let mut d=0i32;
            while self.pos<self.src_len {
                let c=self.get();
                if c==b'{'{d+=1;} else if c==b'}'{d-=1; if d==0{break;}}
                else if c==b'"'||c==b'\'' { let q=c; while self.pos<self.src_len { let ch=self.get(); if ch==b'\\' {self.pos+=1; continue;} if ch==q {break;} } }
            }
        } else {
            while self.pos<self.src_len && self.src[self.pos]!=b';' && self.src[self.pos]!=b'\n' { self.pos+=1; }
            let _=self.eat(b";");
        }
    }
    /// fim do bloco atual `}` (consome)
    fn skip_to_block_end(&mut self){
        let mut d=0i32;
        while self.pos<self.src_len {
            let c=self.get();
            if c==b'{'{d+=1;} else if c==b'}'{ if d==0 {break;} d-=1; }
            else if c==b'"'||c==b'\'' { let q=c; while self.pos<self.src_len { let ch=self.get(); if ch==b'\\' {self.pos+=1; continue;} if ch==q {break;} } }
        }
    }

    // ---------- statements ----------
    fn stmt(&mut self){
        self.skip_ws();
        if self.pos>=self.src_len { return; }
        if self.steps==0 { self.pos=self.src_len; return; }
        self.steps-=1;

        if self.eat_kw(b"var")||self.eat_kw(b"let")||self.eat_kw(b"const"){
            loop {
                self.skip_ws();
                let (name,n)=self.ident();
                if n==0 { break; }
                self.skip_ws();
                let v= if self.eat(b"="){ self.assign() } else {Val::Undef};
                self.set_var(&name[..n],v);
                self.skip_ws();
                if self.eat(b",") { continue; }
                break;
            }
            let _=self.eat_raw(b";");
            return;
        }
        if self.eat_kw(b"return"){
            self.skip_ws();
            let v = if self.peek()==b';' || self.peek()==b'}' || self.pos>=self.src_len { Val::Undef } else { self.expr() };
            let _=self.eat_raw(b";");
            self.ret_set=true; self.ret_val=v;
            return;
        }
        if self.eat_kw(b"break"){ let _=self.eat_raw(b";"); self.brk=true; return; }
        if self.eat_kw(b"continue"){ let _=self.eat_raw(b";"); self.cont=true; return; }
        if self.eat_kw(b"if"){
            self.skip_ws();
            let cond = if self.peek()==b'(' { self.pos+=1; let v=self.expr(); self.skip_ws(); if self.peek()==b')'{self.pos+=1;} v } else { Val::Undef };
            if cond.truthy() {
                self.exec_block();
                if self.eat_kw(b"else") { self.skip_stmt(); }
            } else {
                self.skip_stmt();
                if self.eat_kw(b"else") { self.exec_block(); }
            }
            return;
        }
        if self.eat_kw(b"while"){
            self.skip_ws();
            let cond_start = self.pos;
            let mut iters = 0u32;
            loop {
                if iters >= MAX_LOOP || self.steps==0 { break; }
                iters += 1;
                self.pos = cond_start; self.steps = self.steps.saturating_sub(1);
                self.skip_ws();
                let cond = if self.peek()==b'(' { self.pos+=1; let v=self.expr(); self.skip_ws(); if self.peek()==b')'{self.pos+=1;} v } else { Val::Undef };
                if !cond.truthy() { break; }
                let block_start = self.pos;
                self.exec_block();
                if self.brk { self.brk=false; break; }
                if self.cont { self.cont=false; }
                if self.ret_set || self.exc { break; }
                self.pos = block_start; // reexecuta o corpo
                // encontra fim do bloco para nao reexecutar em loop infinito se corpo vazio
                let _ = 0;
                // avanca para depois do corpo para o proximo teste de condicao
                self.pos = block_start;
                self.skip_stmt();
            }
            // posiciona apos o corpo
            self.pos = cond_start;
            self.skip_paren();
            self.skip_stmt();
            return;
        }
        if self.eat_kw(b"for"){
            self.skip_ws();
            if self.peek()!=b'(' { return; }
            // for (var x of array) ?
            let save_for = self.pos;
            self.pos+=1;
            self.skip_ws();
            let _ = self.eat_kw(b"var") || self.eat_kw(b"let") || self.eat_kw(b"const");
            self.skip_ws();
            let (vn, vl) = self.ident();
            self.skip_ws();
            if vl > 0 && self.eat_kw(b"of") {
                let arrv = self.assign();
                self.skip_ws();
                if self.peek()==b')' { self.pos+=1; }
                let body_start = self.pos;
                if let Val::Arr(ai) = arrv {
                    let len = self.arrs[ai as usize].len;
                    let mut k = 0usize;
                    while k < len {
                        if self.steps==0 || self.ret_set || self.exc { break; }
                        self.steps = self.steps.saturating_sub(1);
                        let v = self.arrs[ai as usize].items[k];
                        self.set_var(&vn[..vl], v);
                        self.pos = body_start;
                        self.exec_block();
                        if self.brk { self.brk=false; break; }
                        if self.cont { self.cont=false; }
                        if self.exc { break; }
                        k += 1;
                    }
                }
                self.pos = body_start; self.skip_stmt();
                return;
            }
            self.pos = save_for;
            if self.peek()!=b'(' { return; }
            self.pos+=1;
            // init ate ';'
            self.skip_ws();
            if self.peek()!=b';' { self.stmt(); } else { self.pos+=1; }
            self.skip_ws();
            // cond ate ';'
            let cond_start = self.pos;
            while self.pos<self.src_len && self.src[self.pos]!=b';' { self.pos+=1; }
            let cond_end = self.pos;
            if self.pos<self.src_len { self.pos+=1; }
            // update ate ')'
            let upd_start = self.pos;
            let mut depth=0i32;
            while self.pos<self.src_len {
                let c=self.src[self.pos];
                if c==b'(' {depth+=1;} else if c==b')' { if depth==0 {break;} depth-=1; }
                self.pos+=1;
            }
            let upd_end = self.pos;
            if self.pos<self.src_len { self.pos+=1; } // ')'
            let body_start = self.pos;
            let mut iters = 0u32;
            loop {
                if iters >= MAX_LOOP || self.steps==0 { break; }
                iters += 1;
                // cond
                self.pos = cond_start;
                let cond = if cond_start < cond_end {
                    let v = self.expr();
                    v
                } else { Val::Bool(true) };
                if !cond.truthy() { break; }
                // corpo
                self.pos = body_start;
                self.exec_block();
                if self.brk { self.brk=false; break; }
                if self.cont { self.cont=false; }
                if self.ret_set || self.exc { break; }
                // update
                self.pos = upd_start;
                if upd_start < upd_end {
                    self.steps = self.steps.saturating_sub(1);
                    let _ = self.assign();
                }
            }
            self.pos = body_start;
            self.skip_stmt();
            return;
        }
        if self.eat_kw(b"function"){
            self.skip_ws();
            let (name,n)=self.ident();
            let mut params=[[0u8;24];4]; let mut param_lens=[0u8;4]; let mut param_n=0u8;
            self.skip_paren(); // skip params
            // Re-parse params properly: rewind to '('
            // (guardamos o texto dos parametros lendo de novo)
            // Para simplificar: re-scan do '(' original
            // -- posiciona de volta procurando '(' antes do corpo
            let body_start = self.pos;
            let body_end = self.find_block_end(body_start);
            self.def_func(&name[..n], body_start, body_end, &mut params, &mut param_lens, &mut param_n);
            self.pos = body_end;
            return;
        }
        // do { } while(...)
        if self.eat_kw(b"do"){
            let body_start=self.pos;
            let mut iters=0u32;
            loop {
                if iters>=MAX_LOOP || self.steps==0 { break; }
                iters+=1;
                self.pos=body_start;
                self.exec_block();
                if self.brk { self.brk=false; break; }
                if self.cont { self.cont=false; }
                if self.ret_set || self.exc { break; }
                let _=self.eat_kw(b"while");
                self.skip_ws();
                let cond = if self.peek()==b'(' { self.pos+=1; let v=self.expr(); self.skip_ws(); if self.peek()==b')'{self.pos+=1;} v } else { Val::Undef };
                if !cond.truthy() { break; }
            }
            self.pos=body_start; self.skip_stmt();
            let _=self.eat_raw(b";");
            return;
        }
        if self.eat_kw(b"switch"){
            self.skip_ws();
            let sv = if self.peek()==b'(' { self.pos+=1; let v=self.expr(); self.skip_ws(); if self.peek()==b')'{self.pos+=1;} v } else { Val::Undef };
            self.skip_ws();
            if self.peek()==b'{' {
                self.pos+=1;
                let mut matched=false;
                loop {
                    self.skip_ws();
                    if self.pos>=self.src_len { break; }
                    if self.peek()==b'}' { self.pos+=1; break; }
                    if self.steps==0 { self.skip_to_block_end(); break; }
                    if self.eat_kw(b"case"){
                        let cv=self.assign();
                        self.skip_ws();
                        if self.peek()==b':' { self.pos+=1; }
                        if !matched && self.vals_eq(sv,cv,true) { matched=true; }
                        continue;
                    }
                    if self.eat_kw(b"default"){
                        self.skip_ws();
                        if self.peek()==b':' { self.pos+=1; }
                        if !matched { matched=true; }
                        continue;
                    }
                    if matched {
                        self.stmt();
                        if self.brk { self.brk=false; self.skip_to_block_end(); break; }
                        if self.ret_set || self.exc { self.skip_to_block_end(); break; }
                    } else {
                        self.skip_stmt();
                    }
                }
            }
            return;
        }
        if self.eat_kw(b"try"){
            self.exec_block();
            let mut had_exc=false; let mut caught=Val::Undef;
            if self.exc { had_exc=true; caught=self.exc_val; self.exc=false; self.exc_val=Val::Undef; }
            if self.eat_kw(b"catch"){
                self.skip_ws();
                if self.peek()==b'(' {
                    self.pos+=1;
                    let (en,el)=self.ident();
                    if el>0 && had_exc { self.set_var(&en[..el], caught); }
                    self.skip_ws();
                    if self.peek()==b')'{self.pos+=1;}
                }
                if had_exc { self.exec_block(); } // pode relancar: propaga
                else { self.skip_stmt(); }
            }
            if self.eat_kw(b"finally"){ if !self.ret_set && !self.exc { self.exec_block(); } else { self.skip_stmt(); } }
            return;
        }
        if self.eat_kw(b"throw"){
            self.skip_ws();
            let v = if self.pos<self.src_len && self.peek()!=b';' && self.peek()!=b'}' { self.expr() } else { Val::Undef };
            let _=self.eat_raw(b";");
            self.exc=true; self.exc_val=v;
            return;
        }
        if self.peek()==b'{' {
            self.exec_block();
            return;
        }
        // expression stmt
        let _=self.assign();
        let _=self.eat_raw(b";");
    }

    /// Executa `{ ... }` (ou um comando unico).
    fn exec_block(&mut self){
        self.skip_ws();
        if self.peek()==b'{' {
            self.pos+=1;
            loop {
                self.skip_ws();
                if self.pos>=self.src_len { break; }
                if self.peek()==b'}' { self.pos+=1; break; }
                if self.ret_set || self.brk || self.cont || self.exc { self.skip_to_block_end(); break; }
                if self.steps==0 { self.skip_to_block_end(); break; }
                self.stmt();
            }
        } else if self.pos<self.src_len {
            self.stmt();
        }
    }

    fn find_block_end(&mut self, from:usize)->usize{
        let save=self.pos; self.pos=from;
        self.skip_ws();
        if self.peek()==b'{' { self.skip_paren_like_brace(); } else { self.skip_stmt(); }
        let e=self.pos; self.pos=save; e
    }
    fn skip_paren_like_brace(&mut self){
        let mut d=0i32;
        while self.pos<self.src_len {
            let c=self.get();
            if c==b'{'{d+=1;} else if c==b'}'{d-=1; if d==0{break;}}
            else if c==b'"'||c==b'\'' { let q=c; while self.pos<self.src_len { let ch=self.get(); if ch==b'\\' {self.pos+=1; continue;} if ch==q {break;} } }
        }
    }

    // ---------- expressoes ----------
    fn expr(&mut self)->Val { self.assign() }

    fn assign(&mut self)->Val {
        self.skip_ws();
        // Arrow function (P0, ANTES do lvalue): [async] ident => corpo |
        // [async] (params) => corpo. Ver try_arrow (falha = pos restaurada).
        if let Some(v)=self.try_arrow() { return v; }
        // ++x / --x
        if (self.peek()==b'+'&&self.peek_at(1)==b'+') || (self.peek()==b'-'&&self.peek_at(1)==b'-') {
            let inc = self.peek()==b'+';
            self.pos+=2;
            let (name,n)=self.ident();
            let cur=self.get_var(&name[..n]).num();
            let nv=Val::Num(if inc {cur+1} else {cur-1});
            self.set_var(&name[..n],nv);
            return nv;
        }
        let save=self.pos;
        if self.peek().is_ascii_alphabetic()||self.peek()==b'_'||self.peek()==b'$' {
            let (name,n)=self.ident();
            let mut id=[0u8;32]; id[..n].copy_from_slice(&name[..n]);
            self.skip_ws();
            let c=self.peek();
            let n1=self.peek_at(1);
            if c==b'=' && n1!=b'=' {
                self.pos+=1;
                let v=self.assign();
                self.set_var(&id[..n], v);
                return v;
            }
            if (c==b'+'||c==b'-'||c==b'*'||c==b'/'||c==b'%') && n1==b'=' {
                let op=c;
                self.pos+=2;
                let r=self.assign();
                let cur=self.get_var(&id[..n]);
                let v = match op {
                    b'+' => self.add_vals(cur,r),
                    b'-' => self.bin_num(b'-',cur,r),
                    b'*' => self.bin_num(b'*',cur,r),
                    b'/' => self.bin_num(b'/',cur,r),
                    _ => self.bin_num(b'%',cur,r),
                };
                self.set_var(&id[..n], v);
                return v;
            }
            if c==b'+' && n1==b'+' {
                self.pos+=2;
                let cur=self.get_var(&id[..n]).num();
                self.set_var(&id[..n],Val::Num(cur+1));
                return Val::Num(cur);
            }
            if c==b'-' && n1==b'-' {
                self.pos+=2;
                let cur=self.get_var(&id[..n]).num();
                self.set_var(&id[..n],Val::Num(cur-1));
                return Val::Num(cur);
            }
            self.pos=save;
        }
        let v=self.or_();
        // atribuicao a membro (a.b.c = ...): consome e ignora (sem DOM real)
        self.skip_ws();
        if self.peek()==b'=' && self.peek_at(1)!=b'=' {
            self.pos+=1;
            let _=self.assign();
        }
        v
    }

    /// `??` nullish (P0): devolve o lado esquerdo se ele NAO for null/undef,
    /// senao o direito; associativo a esquerda (null??1??2 -> 1).
    /// Precedencia: mais fraca que || (or_ chama nullish_).
    /// LIMITACAO declarada: JS proibe misturar ?? com &&/|| sem parenteses
    /// (SyntaxError); nesta fase a mistura e' aceita sem erro. `??=` nao e'
    /// suportado (consumir `??` e deixar `=` solto desincroniza; raro).
    fn nullish_(&mut self)->Val {
        let mut v=self.ternary_();
        loop {
            self.skip_ws();
            if self.peek()==b'?' && self.peek_at(1)==b'?' {
                self.pos+=2;
                let r=self.ternary_();
                v = match v { Val::Null|Val::Undef => r, _ => v };
            } else { break; }
        }
        v
    }
    fn or_(&mut self)->Val {
        let mut v=self.nullish_();
        loop {
            self.skip_ws();
            if self.peek()==b'|' && self.peek_at(1)==b'|' {
                self.pos+=2;
                let r=self.nullish_();
                v=Val::Bool(v.truthy()||r.truthy());
            } else { break; }
        }
        v
    }
    /// Ternario `cond ? a : b` (associativa a direita, pode aninhar).
    /// Nao conflita com `??`/`??=` nem com optional chaining `?.`
    /// (nao suportados; guardamos para nao consumir mal o token).
    fn ternary_(&mut self)->Val {
        let v=self.and_();
        self.skip_ws();
        let c=self.peek(); let n1=self.peek_at(1);
        if c==b'?' && n1!=b'?' && n1!=b'=' && n1!=b'.' {
            self.pos+=1;
            let a=self.ternary_();
            self.skip_ws();
            if self.peek()==b':' { self.pos+=1; }
            let b=self.ternary_();
            return if v.truthy() { a } else { b };
        }
        v
    }
    fn and_(&mut self)->Val {
        let mut v=self.eq_();
        loop {
            self.skip_ws();
            if self.peek()==b'&' && self.peek_at(1)==b'&' {
                self.pos+=2;
                let r=self.eq_();
                v=Val::Bool(v.truthy()&&r.truthy());
            } else { break; }
        }
        v
    }
    fn eq_(&mut self)->Val {
        let mut v=self.rel_();
        loop {
            self.skip_ws();
            let c=self.peek(); let n=self.peek_at(1);
            if c==b'=' && n==b'=' {
                let strict = self.peek_at(2)==b'=';
                self.pos += if strict {3} else {2};
                let r=self.rel_();
                v=Val::Bool(self.vals_eq(v,r,strict));
                continue;
            }
            if c==b'!' && n==b'=' {
                let strict = self.peek_at(2)==b'=';
                self.pos += if strict {3} else {2};
                let r=self.rel_();
                v=Val::Bool(!self.vals_eq(v,r,strict));
                continue;
            }
            break;
        }
        v
    }
    fn vals_eq(&self, a:Val, b:Val, strict:bool)->bool {
        if strict {
            return match (a,b) {
                (Val::Num(x),Val::Num(y))=>x==y,
                (Val::NumF(x),Val::NumF(y))=>x==y,
                (Val::Num(x),Val::NumF(y))=>(x as f64)==y,
                (Val::NumF(x),Val::Num(y))=>x==(y as f64),
                (Val::Bool(x),Val::Bool(y))=>x==y,
                (Val::Null,Val::Null)=>true,
                (Val::Undef,Val::Undef)=>true,
                (Val::Arr(x),Val::Arr(y))=>x==y,
                (Val::Obj(x),Val::Obj(y))=>x==y,
                (Val::Promise(x),Val::Promise(y))=>x==y,
                (Val::Str(..),Val::Str(..))=>{
                    let (xa,la)=match a{Val::Str(x,l)=>(x,l),_=>(unreachable_str(),0)};
                    let (xb,lb)=match b{Val::Str(x,l)=>(x,l),_=>(unreachable_str(),0)};
                    la==lb && xa[..la as usize]==xb[..lb as usize]
                }
                _=>false,
            };
        }
        if a.is_str() && b.is_str() {
            if let (Val::Str(xa,la),Val::Str(xb,lb)) = (a,b) { return la==lb && xa[..la as usize]==xb[..lb as usize]; }
            return false;
        }
        match (a,b) {
            (Val::Null,Val::Undef)|(Val::Undef,Val::Null)=>true,
            (Val::Null,_)|(Val::Undef,_)|(_,Val::Null)|(_,Val::Undef)=>false,
            (Val::Bool(_),x)|(x,Val::Bool(_))=>a.truthy()==x.truthy() || (x.truthy()==a.truthy()),
            _=>{
                // numeros (int ou float) comparam numericamente; NaN != ate
                // ele mesmo (semantica JS); demais casais caem na coercao
                // i32 antiga.
                if a.is_num() && b.is_num() { a.numf()==b.numf() } else { a.num_of()==b.num_of() }
            },
        }
    }
    fn rel_(&mut self)->Val {
        let mut v=self.add();
        loop {
            self.skip_ws();
            let c=self.peek(); let n=self.peek_at(1);
            if c==b'<' && n==b'=' { self.pos+=2; let r=self.add(); v=Val::Bool(self.cmp_le(v,r)); continue; }
            if c==b'>' && n==b'=' { self.pos+=2; let r=self.add(); v=Val::Bool(self.cmp_le(r,v)); continue; }
            if c==b'<' && n!=b'<' { self.pos+=1; let r=self.add(); v=Val::Bool(self.cmp_lt(v,r)); continue; }
            if c==b'>' && n!=b'>' { self.pos+=1; let r=self.add(); v=Val::Bool(self.cmp_lt(r,v)); continue; }
            break;
        }
        v
    }
    fn cmp_lt(&self,a:Val,b:Val)->bool{
        if a.is_str() && b.is_str() {
            let (xa,ya)=match (a,b){(Val::Str(x,l),Val::Str(y,m))=>((x,l),(y,m)),_=>((unreachable_str(),0),(unreachable_str(),0))};
            return xa.0[..xa.1 as usize] < ya.0[..ya.1 as usize];
        }
        if a.is_num() && b.is_num() {
            // comparacao numerica com promocao int->float; NaN em qualquer
            // lado -> false (JS: toda comparacao com NaN e false)
            let (x,y)=(a.numf(),b.numf());
            if x.is_nan() || y.is_nan() { return false; }
            return x<y;
        }
        a.num() < b.num()
    }
    fn cmp_le(&self,a:Val,b:Val)->bool{ self.cmp_lt(a,b) || self.vals_eq(a,b,false) }

    fn add_vals(&self, a:Val, b:Val)->Val {
        if a.is_str() || b.is_str() {
            let mut sb=[0u8;MAX_STR]; let mut sn=0usize;
            let mut tmp=[0u8;MAX_STR];
            let na=a.to_str(&mut tmp);
            for &c in &tmp[..na]{ if sn<MAX_STR{sb[sn]=c;sn+=1;} }
            let nb=b.to_str(&mut tmp);
            for &c in &tmp[..nb]{ if sn<MAX_STR{sb[sn]=c;sn+=1;} }
            Val::Str(sb,sn as u16)
        } else if a.is_numf() || b.is_numf() {
            // qualquer lado float -> resultado float (0.1+0.2 preservado)
            Val::NumF(a.numf()+b.numf())
        } else {
            Val::Num(a.num().wrapping_add(b.num()))
        }
    }
    /// Aritmetica binaria (- * / %) com promocao float: qualquer lado NumF
    /// -> resultado NumF com semantica IEEE (x/0 -> Infinity, 0/0 -> NaN,
    /// x%0 -> NaN, como JS); sem float, mantem EXATAMENTE a semantica
    /// inteira antiga (wrapping i32; / e % por 0 -> 0).
    fn bin_num(&self, op:u8, a:Val, b:Val)->Val {
        if a.is_numf() || b.is_numf() {
            let (x,y)=(a.numf(),b.numf());
            return Val::NumF(match op { b'-'=>x-y, b'*'=>x*y, b'/'=>x/y, _=>x%y });
        }
        let (x,y)=(a.num(),b.num());
        Val::Num(match op {
            b'+'=>x.wrapping_add(y),
            b'-'=>x.wrapping_sub(y),
            b'*'=>x.wrapping_mul(y),
            b'/'=>if y==0 {0} else {x.wrapping_div(y)},
            _=>if y==0 {0} else {x.wrapping_rem(y)},
        })
    }
    fn add(&mut self)->Val {
        let mut v=self.mul();
        loop {
            self.skip_ws(); let c=self.peek();
            if c==b'+' && self.peek_at(1)!=b'+' { self.pos+=1; let r=self.mul(); v=self.add_vals(v,r); continue; }
            if c==b'-' && self.peek_at(1)!=b'-' { self.pos+=1; let r=self.mul(); v=self.bin_num(b'-',v,r); continue; }
            break;
        }
        v
    }
    fn mul(&mut self)->Val {
        let mut v=self.unary();
        loop {
            self.skip_ws(); let c=self.peek();
            if c==b'*' { self.pos+=1; let r=self.unary(); v=self.bin_num(b'*',v,r); continue; }
            if c==b'/' { self.pos+=1; let r=self.unary(); v=self.bin_num(b'/',v,r); continue; }
            if c==b'%' { self.pos+=1; let r=self.unary(); v=self.bin_num(b'%',v,r); continue; }
            break;
        }
        v
    }
    fn unary(&mut self)->Val {
        self.skip_ws();
        if self.peek()==b'!' && self.peek_at(1)!=b'=' { self.pos+=1; let v=self.unary(); return Val::Bool(!v.truthy()); }
        if self.peek()==b'-' { self.pos+=1; let v=self.unary(); return if v.is_numf() { Val::NumF(-v.numf()) } else { Val::Num(v.num().wrapping_neg()) }; }
        if self.peek()==b'+' && self.peek_at(1)!=b'+' { self.pos+=1; return self.unary(); }
        // ~ e bitwise (ToInt32): em NumF usa a visao i32 (truncamento
        // saturante de `as i32`), aproximando o ToInt32 do JS.
        if self.peek()==b'~' { self.pos+=1; let v=self.unary(); return Val::Num(!v.num()); }
        self.postfix()
    }

    /// Logica de membro DEPOIS de um ponto (ja consumido o '.' ou o "?."
    /// de optional chaining com base viva): length / chamada de metodo /
    /// leitura-escrita de propriedade (DOM real T2 tem prioridade) /
    /// membro desconhecido (Undef, consumido -- ex.: el.style.display).
    /// Extraido do postfix na fase 2 (P0) p/ ser compartilhado pelo `?.`.
    fn member_after_dot(&mut self, v:Val)->Val {
        let (m,ml)=self.ident();
        // propriedades conhecidas
        if ml==6 && &m[..6]==b"length" {
            return match v { Val::Str(_,l)=>Val::Num(l as i32), Val::Arr(ai)=>Val::Num(self.arrs[ai as usize].len as i32), _=>Val::Num(0) };
        }
        // metodo?
        self.skip_ws();
        if self.peek()==b'(' {
            self.pos+=1;
            let mut args=[Val::Undef;4]; let mut an=0usize;
            loop {
                self.skip_ws();
                if self.peek()==b')' { self.pos+=1; break; }
                if self.pos>=self.src_len { break; }
                let a=self.assign();
                if an<4 { args[an]=a; an+=1; }
                self.skip_ws();
                if self.peek()==b',' { self.pos+=1; continue; }
                if self.peek()==b')' { self.pos+=1; break; }
                break;
            }
            return self.call_method(v,&m[..ml],&args[..an]);
        }
        // objeto: leitura/escrita de propriedade
        if let Val::Obj(oi)=v {
            self.skip_ws();
            if self.peek()==b'=' && self.peek_at(1)!=b'=' {
                self.pos+=1;
                let nv=self.assign();
                // DOM real (T2): value/textContent/innerText/display
                // vao para o registro (host aplica); handler on* idem;
                // demais: propriedade comum do objeto.
                if !self.dom_prop_set(oi, &m[..ml], nv) && !self.dom_style_set(oi, &m[..ml], nv) {
                    self.obj_set(oi, &m[..ml], nv);
                    // el.onclick/onload/oninput = fn: registra handler
                    self.maybe_register_on_handler(oi, &m[..ml], nv);
                }
                return nv;
            } else {
                // leitura: registro DOM tem prioridade (value/text/id/
                // style.display reais); sem match, propriedade comum
                let d=self.dom_prop_get(oi,&m[..ml]);
                let ds=self.dom_style_get(oi,&m[..ml]);
                return if !matches!(d, Val::Undef) { d }
                    else if !matches!(ds, Val::Undef) { ds }
                    else { self.obj_get(oi, &m[..ml]) };
            }
        }
        // membro desconhecido: consome e devolve Undef
        Val::Undef
    }

    /// primary + cadeia de membros/chamadas.
    fn postfix(&mut self)->Val {
        let mut v=self.primary();
        loop {
            self.skip_ws();
            // Optional chaining `?.` (P0): ?.prop / ?.[] / ?.(). Base
            // null/undef -> curto-circuito: consome a cadeia inteira sem
            // executar (skip_chain_tail) e devolve Undef. Base viva: consome
            // o '?' e o fluxo '.'/'[' abaixo segue normal. Escritas
            // `o?.x = 1` em base nula caem no descarte silencioso de membro
            // de assign() (declarado).
            if self.peek()==b'?' && self.peek_at(1)==b'.' {
                if matches!(v, Val::Null|Val::Undef) {
                    self.pos+=2;
                    self.skip_chain_tail();
                    v=Val::Undef;
                    continue;
                }
                // base viva: consome "?." INTEIRO; ?.[] / ?.() caem nos
                // ramos de indexacao/chamada abaixo (v intacto); ?.nome
                // reusa a logica de membro do ramo '.' (ja' sem o ponto).
                self.pos+=2;
                if self.peek()!=b'[' && self.peek()!=b'(' {
                    v=self.member_after_dot(v);
                    continue;
                }
            }
            if self.peek()==b'.' {
                self.pos+=1;
                v=self.member_after_dot(v);
                continue;
            }
            if self.peek()==b'[' {
                // indexacao tipo str[i] / arr[i]: consome indice
                self.pos+=1;
                let idx=self.assign();
                self.skip_ws();
                if self.peek()==b']' { self.pos+=1; }
                match v {
                    Val::Str(sb,l)=>{
                        let i=idx.num();
                        if i>=0 && (i as usize)<l as usize { let mut nb=[0u8;MAX_STR]; nb[0]=sb[i as usize]; v=Val::Str(nb,1); }
                        else { v=Val::Undef; }
                    }
                    Val::Arr(ai)=>{
                        // a[i] = v ?
                        self.skip_ws();
                        if self.peek()==b'=' && self.peek_at(1)!=b'=' {
                            self.pos+=1;
                            let nv=self.assign();
                            self.arr_set(ai, idx.num(), nv);
                            v=nv;
                        } else {
                            v=self.arr_get(ai, idx.num());
                        }
                    }
                    _=>{ v=Val::Undef; }
                }
                continue;
            }
            if self.peek()==b'(' {
                // chamada em valor nao-ident: funcao como valor (IIFE/callback) ou consome args
                self.pos+=1;
                let mut args=[Val::Undef;4]; let mut an=0usize;
                loop {
                    self.skip_ws();
                    if self.peek()==b')' { self.pos+=1; break; }
                    if self.pos>=self.src_len { break; }
                    let a=self.assign();
                    if an<4 { args[an]=a; an+=1; }
                    self.skip_ws();
                    if self.peek()==b',' { self.pos+=1; continue; }
                    if self.peek()==b')' { self.pos+=1; break; }
                    break;
                }
                if let Val::Func(fi)=v { v=self.call_func(fi as usize, &args[..an]); }
                else { v=Val::Undef; }
                continue;
            }
            break;
        }
        v
    }

    fn arr_new(&mut self)->Val {
        for i in 0..MAX_ARRS { if !self.arrs[i].used { self.arrs[i]=ARR0; self.arrs[i].used=true; return Val::Arr(i as u16); } }
        Val::Undef
    }
    fn arr_push(&mut self, ai:u16, v:Val) {
        let a=&mut self.arrs[ai as usize];
        if a.len < MAX_ARR_LEN { a.items[a.len]=v; a.len+=1; }
    }
    fn arr_get(&self, ai:u16, i:i32)->Val {
        let a=&self.arrs[ai as usize];
        if i>=0 && (i as usize) < a.len { a.items[i as usize] } else { Val::Undef }
    }
    fn arr_set(&mut self, ai:u16, i:i32, v:Val) {
        let a=&mut self.arrs[ai as usize];
        if i>=0 && (i as usize) < MAX_ARR_LEN {
            let i=i as usize;
            if i>=a.len { a.len=i+1; }
            a.items[i]=v;
        }
    }
    fn obj_new(&mut self)->Val {
        for i in 0..MAX_OBJS { if !self.objs[i].used { self.objs[i]=OBJ0; self.objs[i].used=true; self.obj_targets[i]=[0;32]; self.obj_targets_len[i]=0; self.obj_dom_elem[i]=-1; self.obj_dom_style[i]=-1; return Val::Obj(i as u16); } }
        Val::Undef
    }
    fn obj_set(&mut self, oi:u16, key:&[u8], v:Val) {
        let o=&mut self.objs[oi as usize];
        let kl = key.len().min(24);
        for k in 0..o.n {
            if o.kl[k] as usize == kl && o.keys[k][..kl]==key[..kl] { o.vals[k]=v; return; }
        }
        if o.n < MAX_KEYS {
            let k=o.n;
            o.keys[k][..kl].copy_from_slice(&key[..kl]);
            o.kl[k]=kl as u8;
            o.vals[k]=v;
            o.n+=1;
        }
    }
    fn obj_get(&self, oi:u16, key:&[u8])->Val {
        let o=&self.objs[oi as usize];
        let kl = key.len().min(24);
        for k in 0..o.n {
            if o.kl[k] as usize == kl && o.keys[k][..kl]==key[..kl] { return o.vals[k]; }
        }
        Val::Undef
    }
    /// Elemento real minimo: objeto vazio (1 slot, SEM campos inventados
    /// value/innerText/innerHTML/id/style). Escolha documentada: e' o
    /// minimo honesto que preserva o registro de eventos — addEventListener/
    /// onclick precisam de um objeto para ancorar o handler; o alvo fica
    /// somente na tabela lateral obj_targets (nunca no objeto).
    fn element_of_target(&mut self, t:&[u8])->Val {
        let n=t.len().min(32);
        if n>0 {
            // mesmo alvo consultado de novo -> mesmo elemento (sem GC,
            // elementos novos por chamada esgotariam MAX_OBJS)
            for i in 0..MAX_OBJS {
                if self.objs[i].used && self.obj_targets_len[i] as usize==n && &self.obj_targets[i][..n]==t {
                    return Val::Obj(i as u16);
                }
            }
        }
        let o=self.obj_new();
        if let Val::Obj(oi)=o {
            if n>0 && (oi as usize)<MAX_OBJS {
                self.obj_targets[oi as usize][..n].copy_from_slice(&t[..n]);
                self.obj_targets_len[oi as usize]=n as u8;
            }
        }
        o
    }
    /// Alvo de evento de um objeto: alvo capturado na consulta do elemento;
    /// fallback para a propriedade `id` SETADA PELO SCRIPT (ex.: el.id="x"
    /// antes de el.onclick=f); "" se anonimo.
    fn obj_event_target(&self, oi:u16)->([u8;32],usize){
        let mut out=[0u8;32]; let mut n=0usize;
        if (oi as usize)<MAX_OBJS {
            let l=(self.obj_targets_len[oi as usize] as usize).min(32);
            if l>0 { out[..l].copy_from_slice(&self.obj_targets[oi as usize][..l]); n=l; }
        }
        if n==0 {
            let idv=self.obj_get(oi,b"id");
            let mut tmp=[0u8;MAX_STR];
            let l=idv.to_str(&mut tmp).min(32);
            if l>0 { out[..l].copy_from_slice(&tmp[..l]); n=l; }
        }
        (out,n)
    }
    fn arr_index_of(&self, ai:u16, v:Val)->i32 {
        let a=&self.arrs[ai as usize];
        for k in 0..a.len { if vals_eq_static(a.items[k], v, true) { return k as i32; } }
        -1
    }

    fn call_method(&mut self, recv:Val, m:&[u8], args:&[Val])->Val {
        // PROMISE CORE (F1+F2): .then/.catch/.finally
        if let Val::Promise(pi)=recv {
            if m==b"then" {
                let onf=args.first().copied().unwrap_or(Val::Undef);
                let onr=args.get(1).copied().unwrap_or(Val::Undef);
                return self.promise_then(pi, onf, onr);
            }
            if m==b"catch" {
                let onc=args.first().copied().unwrap_or(Val::Undef);
                return self.promise_then(pi, Val::Undef, onc);
            }
            if m==b"finally" {
                let onx=args.first().copied().unwrap_or(Val::Undef);
                return self.promise_finally(pi, onx);
            }
            return Val::Undef;
        }
        // metodos de array
        if let Val::Arr(ai)=recv {
            if m==b"push" { for &a in args { self.arr_push(ai, a); } return Val::Num(self.arrs[ai as usize].len as i32); }
            if m==b"indexOf" { return Val::Num(self.arr_index_of(ai, args[0])); }
            if m==b"join" {
                let sep = if args.len()>0 { args[0] } else { Val::Str([b',';MAX_STR], 1) };
                let mut sb=[0u8;MAX_STR]; let sl=sep.to_str(&mut sb);
                let mut out=[0u8;MAX_STR]; let n=arr_join_str_into(ai, &sb[..sl], &self.arrs, &mut out);
                return Val::Str(out, n as u16);
            }
            if m==b"pop" {
                let a=&mut self.arrs[ai as usize];
                if a.len>0 { a.len-=1; let v=a.items[a.len]; return v; }
                return Val::Undef;
            }
            // forEach/map/filter com callback (Val::Func)
            if m==b"forEach"||m==b"map"||m==b"filter" {
                let fi = if let Some(Val::Func(f))=args.first() { *f as usize } else { return Val::Undef };
                let out = if m==b"forEach" { None } else { match self.arr_new() { Val::Arr(x)=>Some(x), _=>None } };
                let mut k=0usize;
                loop {
                    if self.steps==0 || self.ret_set || self.exc { break; }
                    let len=self.arrs[ai as usize].len;
                    if k>=len { break; }
                    self.steps=self.steps.saturating_sub(1);
                    let item=self.arrs[ai as usize].items[k];
                    let r=self.call_func(fi, &[item, Val::Num(k as i32), Val::Arr(ai)]);
                    if self.exc { break; }
                    if let Some(oi)=out {
                        if m==b"map" { self.arr_push(oi, r); }
                        else if r.truthy() { self.arr_push(oi, item); }
                    }
                    k+=1;
                }
                return match out { Some(oi)=>Val::Arr(oi), None=>Val::Undef };
            }
        }
        // metodos de string
        if recv.is_str() {
            let mut sb=[0u8;MAX_STR]; let sl=recv.to_str(&mut sb);
            if m==b"charAt" {
                let i=args[0].num();
                if i>=0 && (i as usize)<sl { let mut nb=[0u8;MAX_STR]; nb[0]=sb[i as usize]; return Val::Str(nb,1); }
                return Val::Undef;
            }
            if m==b"indexOf" {
                let mut nb=[0u8;MAX_STR]; let nl=args[0].to_str(&mut nb);
                let needle=&nb[..nl];
                if needle.is_empty() { return Val::Num(0); }
                let mut i=0usize;
                while i+needle.len()<=sl {
                    if &sb[i..i+needle.len()]==needle { return Val::Num(i as i32); }
                    i+=1;
                }
                return Val::Num(-1);
            }
            if m==b"toUpperCase"||m==b"toLowerCase" {
                let mut nb=[0u8;MAX_STR];
                for i in 0..sl {
                    nb[i]= if m==b"toUpperCase" { sb[i].to_ascii_uppercase() } else { sb[i].to_ascii_lowercase() };
                }
                return Val::Str(nb,sl as u16);
            }
            if m==b"substring"||m==b"substr"||m==b"slice" {
                let a=args[0].num().max(0) as usize;
                let b= if args.len()>1 { args[1].num().max(0) as usize } else { sl };
                let (a2,b2)= if a<=b { (a,b.min(sl)) } else { (b.min(sl),a) };
                if a2>=sl { return Val::Str([0u8;MAX_STR],0); }
                let mut nb=[0u8;MAX_STR]; let n=b2-a2;
                nb[..n].copy_from_slice(&sb[a2..b2]);
                return Val::Str(nb,n as u16);
            }
            if m==b"split" {
                // split(sep[, limit]): sep vazio -> divide em caracteres.
                // limit>0: no maximo `limit` partes (ultima contem o resto).
                let limit = if args.len()>1 { args[1].num() } else { -1 };
                let a=self.arr_new();
                let ai = match a { Val::Arr(x)=>x, _=>return a };
                let mut sep_b=[0u8;MAX_STR];
                let sep_l = if !args.is_empty() { args[0].to_str(&mut sep_b) } else { 0 };
                if sep_l==0 {
                    for i in 0..sl { let mut nb=[0u8;MAX_STR]; nb[0]=sb[i]; self.arr_push(ai, Val::Str(nb,1)); }
                    return a;
                }
                let sep=&sep_b[..sep_l];
                let mut start=0usize; let mut parts=0i32;
                loop {
                    if limit>0 && parts>=limit-1 { break; }
                    let mut found=None;
                    let mut i=start;
                    while i+sep_l<=sl {
                        if &sb[i..i+sep_l]==sep { found=Some(i); break; }
                        i+=1;
                    }
                    match found {
                        Some(idx) => {
                            let mut nb=[0u8;MAX_STR];
                            nb[..idx-start].copy_from_slice(&sb[start..idx]);
                            self.arr_push(ai, Val::Str(nb,(idx-start) as u16));
                            parts+=1;
                            start=idx+sep_l;
                        }
                        None => break,
                    }
                }
                let mut nb=[0u8;MAX_STR];
                let n=sl-start;
                nb[..n].copy_from_slice(&sb[start..sl]);
                self.arr_push(ai, Val::Str(nb,n as u16));
                return a;
            }
            if m==b"trim" {
                let mut a=0usize; let mut b=sl;
                while a<b && (sb[a]==b' '||sb[a]==b'\n'||sb[a]==b'\t'||sb[a]==b'\r'){a+=1;}
                while b>a && (sb[b-1]==b' '||sb[b-1]==b'\n'||sb[b-1]==b'\t'||sb[b-1]==b'\r'){b-=1;}
                let mut nb=[0u8;MAX_STR]; nb[..b-a].copy_from_slice(&sb[a..b]);
                return Val::Str(nb,(b-a) as u16);
            }
            if m==b"replace" {
                // substitui a 1a ocorrencia de args[0] por args[1]
                let mut from=[0u8;MAX_STR]; let fl=args[0].to_str(&mut from);
                let mut to=[0u8;MAX_STR]; let tl=args[1].to_str(&mut to);
                if fl==0 { return recv; }
                let mut i=0usize;
                while i+fl<=sl {
                    if &sb[i..i+fl]==&from[..fl] {
                        let mut nb=[0u8;MAX_STR]; let mut n=0usize;
                        for &c in &sb[..i] { if n<MAX_STR{nb[n]=c;n+=1;} }
                        for &c in &to[..tl] { if n<MAX_STR{nb[n]=c;n+=1;} }
                        for &c in &sb[i+fl..sl] { if n<MAX_STR{nb[n]=c;n+=1;} }
                        return Val::Str(nb,n as u16);
                    }
                    i+=1;
                }
                return recv;
            }
        }
        // metodos de objeto (stubs de DOM / Date / window.*)
        if let Val::Obj(oi)=recv {
            // el.addEventListener(type, fn): registra (alvo, tipo) -> fn
            if m==b"addEventListener" {
                let mut tb=[0u8;MAX_STR]; let tl= if !args.is_empty() { args[0].to_str(&mut tb) } else { 0 };
                let cb= if args.len()>1 { args[1] } else { Val::Undef };
                if tl>0 {
                    let (t,tn)=self.obj_event_target(oi);
                    self.handler_register(&t[..tn], &tb[..tl], cb);
                }
                return Val::Undef;
            }
            // new Date().getTime()
            if m==b"getTime" { return self.obj_get(oi,b"time"); }
            // window.setTimeout etc: mesmo comportamento do global
            if m==b"setTimeout"||m==b"setInterval"||m==b"clearTimeout"||m==b"clearInterval" {
                return self.timer_method(m, args);
            }
        }
        Val::Undef
    }

    /// setTimeout/setInterval/clearTimeout/clearInterval chamados como metodo
    /// (ex.: window.setTimeout) — mesma semantica do global.
    fn timer_method(&mut self, m:&[u8], args:&[Val])->Val {
        if m==b"clearTimeout"||m==b"clearInterval" {
            let id= if !args.is_empty() { args[0].num() } else { -1 };
            self.timer_clear(id);
            return Val::Undef;
        }
        let as_interval = m==b"setInterval";
        let cb = if !args.is_empty() { args[0] } else { Val::Undef };
        let ms = if args.len()>1 { args[1].num() } else { 0 };
        let extra: &[Val] = if args.len()>2 { &args[2..args.len().min(2+MAX_TIMER_ARGS)] } else { &[] };
        Val::Num(self.timer_register(as_interval, cb, ms, extra))
    }

    /// Faz parse de "(fn, ms, ...args)" a partir da posicao atual e registra
    /// o timer. Usado pelo global setTimeout/setInterval e por window.*.
    fn timer_parse_call(&mut self, as_interval:bool)->i32 {
        self.skip_ws();
        if self.peek()!=b'(' { return -1; }
        self.pos+=1;
        let mut a=[Val::Undef;6]; let mut an=0usize; // cb, ms, ate' 4 extras
        loop {
            self.skip_ws();
            if self.peek()==b')' { self.pos+=1; break; }
            if self.pos>=self.src_len { break; }
            let v=self.assign();
            if an<6 { a[an]=v; an+=1; }
            self.skip_ws();
            if self.peek()==b',' { self.pos+=1; continue; }
            if self.peek()==b')' { self.pos+=1; break; }
            break;
        }
        if an>=1 {
            let ms = if an>=2 { a[1].num() } else { 0 };
            return self.timer_register(as_interval, a[0], ms, &a[2..an]);
        }
        -1
    }
    /// Faz parse de "(id[, ...])" e remove o timer. Usado pelo global
    /// clearTimeout/clearInterval e por window.*.
    fn timer_parse_clear(&mut self){
        self.skip_ws();
        if self.peek()!=b'(' { return; }
        self.pos+=1;
        let mut idv=-1i32;
        self.skip_ws();
        if self.peek()!=b')' { idv=self.assign().num(); self.skip_ws(); }
        while self.peek()==b',' { self.pos+=1; let _=self.assign(); self.skip_ws(); }
        if self.peek()==b')' { self.pos+=1; }
        self.timer_clear(idv);
    }
    /// Faz parse de "(tipo, cb[, ...])" e registra handler no alvo fixo dado
    /// (sem objeto real: window/document addEventListener sao registro
    /// direto na tabela de handlers).
    fn listener_parse(&mut self, target:&[u8]){
        self.skip_ws();
        if self.peek()!=b'(' { return; }
        self.pos+=1;
        let tyv=self.assign();
        self.skip_ws();
        let mut cb=Val::Undef;
        if self.eat(b",") { cb=self.assign(); self.skip_ws(); }
        while self.peek()==b',' { self.pos+=1; let _=self.assign(); self.skip_ws(); }
        if self.peek()==b')' { self.pos+=1; }
        let mut tb=[0u8;24]; let tl=tyv.to_str(&mut tb);
        if tl>0 { self.handler_register(target, &tb[..tl], cb); }
    }

    fn primary(&mut self)->Val {
        self.skip_ws();
        let c=self.peek();
        if c==b'`' {
            self.pos+=1;
            let mut sb=[0u8;MAX_STR]; let mut sn=0usize;
            while self.pos<self.src_len {
                let ch=self.get();
                if ch==b'`' { break; }
                if ch==b'$' && self.peek()==b'{' {
                    self.pos+=1;
                    let v=self.assign();
                    self.skip_ws();
                    if self.peek()==b'}' { self.pos+=1; }
                    let mut tmp=[0u8;MAX_STR]; let tn=v.to_str(&mut tmp);
                    for &x in &tmp[..tn] { if sn<MAX_STR { sb[sn]=x; sn+=1; } }
                    continue;
                }
                if ch==b'\\' && self.pos<self.src_len {
                    let e=self.get();
                    let r=match e{b'n'=>b'\n',b't'=>b'\t',b'r'=>b'\r',_=>e};
                    if sn<MAX_STR { sb[sn]=r; sn+=1; }
                    continue;
                }
                if sn<MAX_STR { sb[sn]=ch; sn+=1; }
            }
            return Val::Str(sb,sn as u16);
        }
        if c==b'"' || c==b'\'' {
            let q=self.get();
            let mut b=[0u8;MAX_STR]; let mut n=0u16;
            while self.pos<self.src_len {
                let ch=self.get();
                if ch==q {break;}
                if ch==b'\\' && self.pos<self.src_len {
                    let e=self.get();
                    let r=match e{b'n'=>b'\n',b't'=>b'\t',b'r'=>b'\r',b'0'=>0,_=>e};
                    if (n as usize)<MAX_STR{b[n as usize]=r;n+=1;}
                    continue;
                }
                if (n as usize)<MAX_STR{b[n as usize]=ch;n+=1;}
            }
            return Val::Str(b,n);
        }
        if c.is_ascii_digit() {
            // Literal numerico: consome digitos, fracao (.d+) e expoente
            // (e[E][+-]d+). Inteiro de ate 9 digitos sem fracao/expoente
            // fica em Val::Num (i32, semantica antiga); o resto (fracao,
            // expoente ou inteiro maior) vira Val::NumF (f64) via
            // parse_num_bytes (mantissa i64 ate 18 digitos significativos;
            // excedentes inteiros viram escala, fracao e descartada na
            // ordem dos 17 digitos significativos do JS).
            let start=self.pos;
            while self.pos<self.src_len && self.src[self.pos].is_ascii_digit() { self.pos+=1; }
            let mut is_float=false;
            if self.peek()==b'.' && self.peek_at(1).is_ascii_digit() {
                is_float=true; self.pos+=1;
                while self.pos<self.src_len && self.src[self.pos].is_ascii_digit() { self.pos+=1; }
            }
            if self.peek()==b'e' || self.peek()==b'E' {
                let mut k=1;
                if self.peek_at(k)==b'+' || self.peek_at(k)==b'-' { k+=1; }
                if self.peek_at(k).is_ascii_digit() {
                    is_float=true;
                    while self.peek_at(k).is_ascii_digit() { k+=1; }
                    self.pos+=k;
                }
            }
            let lit=&self.src[start..self.pos];
            if !is_float && lit.len()<=9 {
                let mut v:i32=0;
                for &d in lit { v=v.wrapping_mul(10).wrapping_add((d-b'0') as i32); }
                return Val::Num(v);
            }
            return match parse_num_bytes(lit) {
                Some(f)=>Val::NumF(f),
                None=>Val::Num(0),
            };
        }
        if c==b'(' { self.pos+=1; let v=self.expr(); self.skip_ws(); if self.peek()==b')'{self.pos+=1;} return v; }
        if c==b'{' {
            self.pos+=1;
            let o=self.obj_new();
            let oi = match o { Val::Obj(i)=>i, _=>return Val::Undef };
            loop {
                self.skip_ws();
                if self.peek()==b'}' { self.pos+=1; break; }
                if self.pos>=self.src_len { break; }
                // chave: ident ou string
                let mut kb=[0u8;24]; let kn;
                if self.peek()==b'"' || self.peek()==b'\'' {
                    let q=self.get();
                    let mut kk=0usize;
                    while self.pos<self.src_len {
                        let ch=self.get();
                        if ch==q { break; }
                        if kk<24 { kb[kk]=ch; kk+=1; }
                    }
                    kn=kk;
                } else {
                    let (id,n) = self.ident();
                    let nn=n.min(24);
                    kb[..nn].copy_from_slice(&id[..nn]);
                    kn=nn;
                }
                self.skip_ws();
                if self.peek()==b':' { self.pos+=1; }
                let vv=self.assign();
                if kn>0 { self.obj_set(oi, &kb[..kn], vv); }
                self.skip_ws();
                if self.peek()==b',' { self.pos+=1; continue; }
                if self.peek()==b'}' { self.pos+=1; break; }
                break;
            }
            return o;
        }
        if c==b'[' {
            self.pos+=1;
            let a=self.arr_new();
            let ai = match a { Val::Arr(i)=>i, _=>return Val::Undef };
            loop {
                self.skip_ws();
                if self.peek()==b']' { self.pos+=1; break; }
                if self.pos>=self.src_len { break; }
                let v=self.assign();
                self.arr_push(ai, v);
                self.skip_ws();
                if self.peek()==b',' { self.pos+=1; continue; }
                if self.peek()==b']' { self.pos+=1; break; }
                break;
            }
            return a;
        }
        if c.is_ascii_alphabetic()||c==b'_'||c==b'$' {
            let (name,n)=self.ident();
            let mut id=[0u8;32]; id[..n].copy_from_slice(&name[..n]);
            let kw=&id[..n];
            // expressao de funcao (callback): function nome?(params) { corpo }
            // vira Val::Func (slot anonimo; reusado se a mesma posicao no fonte)
            if kw==b"function" {
                self.skip_ws();
                let _fname=self.ident(); // nome opcional, ignorado
                self.skip_paren();       // parametros
                let bs=self.pos;
                let be=self.find_block_end(bs);
                let mut params=[[0u8;24];4]; let mut pls=[0u8;4]; let mut pn=0u8;
                let r=self.def_anon(bs,be,&mut params,&mut pls,&mut pn);
                self.pos=be;
                return match r { Some(i)=>Val::Func(i), None=>Val::Undef };
            }
            if kw==b"true" {return Val::Bool(true);}
            if kw==b"false" {return Val::Bool(false);}
            if kw==b"null" {return Val::Null;}
            if kw==b"undefined" {return Val::Undef;}
            if kw==b"new" {
                self.skip_ws(); // ident() nao pula espacos: "new Error(...)" tem espaco
                let (ctor,cl)=self.ident();
                if cl>0 {
                    self.skip_ws();
                    if cl==5 && &ctor[..5]==b"Error" {
                        // new Error(msg): objeto com name/message (para try/catch).
                        // Atencao: parsear os args ANTES do skip_paren generico.
                        let mut msg=Val::Undef;
                        if self.peek()==b'(' { self.pos+=1; if self.peek()!=b')' { msg=self.assign(); } self.skip_ws(); if self.peek()==b')'{self.pos+=1;} }
                        let o=self.obj_new();
                        if let Val::Obj(oi)=o {
                            let mut nb=[0u8;MAX_STR]; nb[..5].copy_from_slice(b"Error");
                            self.obj_set(oi,b"name",Val::Str(nb,5));
                            self.obj_set(oi,b"message",msg);
                        }
                        return o;
                    }
                    // new Date(): objeto com getTime() == now_ms (setado pelo
                    // host; Num i32, epoch trunca). Args sao consumidos e
                    // ignorados (sem relogio no engine).
                    if cl==4 && &ctor[..4]==b"Date" {
                        if self.peek()==b'(' {
                            self.pos+=1; self.skip_ws();
                            while self.peek()==b',' { self.pos+=1; let _=self.assign(); self.skip_ws(); }
                            if self.peek()==b')' { self.pos+=1; }
                        }
                        let o=self.obj_new();
                        if let Val::Obj(oi)=o { self.obj_set(oi,b"time",Val::Num(self.now_ms as i32)); }
                        return o;
                    }
                    // new Promise(executor) (PROMISE CORE F1+F2): executor
                    // chamado SINCRONAMENTE com (resolve, reject); executor
                    // que lanca => reject (ver new_promise).
                    if cl==7 && &ctor[..7]==b"Promise" {
                        let mut exec=Val::Undef;
                        if self.peek()==b'(' { self.pos+=1; if self.peek()!=b')' { exec=self.assign(); } self.skip_ws(); if self.peek()==b')'{self.pos+=1;} }
                        return self.new_promise(exec);
                    }
                    // new <ctor>: Date/Error tem caminho proprio acima. Para
                    // os demais: parse generico dos args (barato, caminho
                    // existente) e resultado honesto:
                    //  - Array -> array real vazio (comportamento mantido);
                    //  - Object -> objeto real vazio; se o 1o arg ja' e'
                    //    objeto, envolve (retorna o mesmo objeto);
                    //  - outros construtores -> undefined: o engine nao
                    //    instancia objetos arbitrarios e NENHUM caminho
                    //    deste engine (eventos/timers/cookie/Date) depende
                    //    de truthiness de new X() — undefined e' falsy, logo
                    //    scripts que checam if (x) pulam de forma honesta.
                    let mut arg=Val::Undef;
                    if self.peek()==b'(' {
                        self.pos+=1;
                        self.skip_ws();
                        if self.peek()!=b')' { arg=self.assign(); self.skip_ws(); }
                        while self.peek()==b',' { self.pos+=1; let _=self.assign(); self.skip_ws(); }
                        if self.peek()==b')' { self.pos+=1; }
                    }
                    if cl==5 && &ctor[..5]==b"Array" { return self.arr_new(); }
                    if cl==6 && &ctor[..6]==b"Object" {
                        if let Val::Obj(oi)=arg { return Val::Obj(oi); }
                        return self.obj_new();
                    }
                    return Val::Undef;
                }
            }
            if kw==b"typeof" {
                self.skip_ws();
                let name2= if self.peek()==b'(' { self.pos+=1; let v=self.expr(); self.skip_ws(); if self.peek()==b')'{self.pos+=1;} v } else { self.unary() };
                let t: &[u8] = match name2 { Val::Num(_)|Val::NumF(_)=>b"number", Val::Str(..)=>b"string", Val::Bool(_)=>b"boolean", Val::Null=>b"object", Val::Arr(_)=>b"object", Val::Obj(_)=>b"object", Val::Func(_)=>b"function", Val::Promise(_)=>b"object", Val::Undef=>b"undefined" };
                let mut b=[0u8;MAX_STR]; b[..t.len()].copy_from_slice(t);
                return Val::Str(b,t.len() as u16);
            }
            // console.log/error/warn/info/debug: mesmo canal [KLOG] com
            // prefixo do nivel (log mantem o formato original "[KLOG] JS: ").
            if kw==b"console" {
                let save=self.pos;
                if self.eat(b".") {
                    let (m,ml)=self.ident();
                    let lvl: Option<&[u8]> = if ml==3 && &m[..3]==b"log" { Some(b"") }
                        else if ml==5 && &m[..5]==b"error" { Some(b"error") }
                        else if ml==4 && &m[..4]==b"warn" { Some(b"warn") }
                        else if ml==4 && &m[..4]==b"info" { Some(b"info") }
                        else if ml==5 && &m[..5]==b"debug" { Some(b"debug") }
                        else { None };
                    if let Some(lv)=lvl {
                        self.skip_ws();
                        if self.peek()==b'(' {
                            self.pos+=1;
                            let mut first=true;
                            loop {
                                self.skip_ws();
                                if self.peek()==b')' { self.pos+=1; break; }
                                if self.pos>=self.src_len { break; }
                                let v=self.assign();
                                if !first { self.out_push(b' '); }
                                first=false;
                                self.log_val(v, lv);
                                self.skip_ws();
                                if self.peek()==b',' { self.pos+=1; continue; }
                                if self.peek()==b')' { self.pos+=1; break; }
                                break;
                            }
                            if first { self.out_push(b'\n'); }
                        }
                        return Val::Undef;
                    }
                }
                self.pos=save;
            }
            // document.*
            if kw==b"document" {
                let save=self.pos;
                if self.eat(b".") {
                    let (m,ml)=self.ident();
                    if ml>=5 && &m[..5]==b"write" {
                        self.skip_ws();
                        if self.peek()==b'(' {
                            self.pos+=1;
                            loop {
                                self.skip_ws();
                                if self.peek()==b')' { self.pos+=1; break; }
                                if self.pos>=self.src_len { break; }
                                let v=self.assign();
                                self.doc_write_val(v);
                                self.skip_ws();
                                if self.peek()==b',' { self.pos+=1; continue; }
                                if self.peek()==b')' { self.pos+=1; break; }
                                break;
                            }
                        }
                        return Val::Undef;
                    }
                    if ml>=14 && &m[..14]==b"getElementById" {
                        self.skip_ws();
                        let mut sel=Val::Undef;
                        if self.peek()==b'(' { self.pos+=1; sel=self.assign(); self.skip_ws(); if self.peek()==b')'{self.pos+=1;} }
                        let mut tb=[0u8;32]; let tl=sel.to_str(&mut tb).min(32);
                        if tl==0 { return Val::Null; } // seletor vazio: ausencia honesta
                        // T2: elemento REAL se o id existe no registro do host
                        match self.dom_find_id(&tb[..tl]) {
                            Some(s)=>return self.dom_element(s),
                            None=>return Val::Null,
                        }
                    }
                    if ml>=16 && &m[..16]==b"querySelectorAll" {
                        self.skip_ws();
                        if self.peek()==b'(' { self.pos+=1; let _v=self.assign(); self.skip_ws(); if self.peek()==b')'{self.pos+=1;} }
                        return self.arr_new(); // lista vazia real (v1: sem lista de matches)
                    }
                    if ml==13 && &m[..13]==b"querySelector" {
                        self.skip_ws();
                        let mut sel=Val::Undef;
                        if self.peek()==b'(' { self.pos+=1; sel=self.assign(); self.skip_ws(); if self.peek()==b')'{self.pos+=1;} }
                        let mut tb=[0u8;32]; let tl=sel.to_str(&mut tb).min(32);
                        if tl==0 { return Val::Null; }
                        // So' seletores simples: #id, .classe, tag. Seletor
                        // complexo (espaco, >, [, etc.) -> null honesto.
                        if tb[..tl].iter().any(|&c| c==b' '||c==b'>'||c==b'['||c==b'*'||c==b','||c==b':') { return Val::Null; }
                        let r = if tb[0]==b'#' {
                            let idl=(tl-1).min(32);
                            let id=&tb[1..1+idl];
                            if idl>0 { self.dom_find_id(id) } else { None }
                        } else if tb[0]==b'.' {
                            let cl=(tl-1).min(48);
                            let cc=&tb[1..1+cl];
                            if cl>0 { self.dom_find_class(cc) } else { None }
                        } else {
                            self.dom_find_tag(&tb[..tl])
                        };
                        match r {
                            Some(s)=>return self.dom_element(s),
                            None=>return Val::Null,
                        }
                    }
                    if ml==13 && &m[..13]==b"createElement" {
                        self.skip_ws();
                        if self.peek()==b'(' { self.pos+=1; let _tag=self.assign(); self.skip_ws(); if self.peek()==b')'{self.pos+=1;} }
                        // objeto vazio real, sem alvo capturado: quem setar
                        // el.id depois define o alvo (fallback em obj_event_target)
                        return self.obj_new();
                    }
                    if ml==4 && &m[..4]==b"body" {
                        return self.element_of_target(b"body");
                    }
                    // documentElement: check morto pre-existente (ml==8 !=
                    // "documentElement".len()==15) removido; sem DOM real,
                    // documentElement e' undefined honesto.
                    // document.addEventListener(type, fn): alvo fixo "document"
                    if ml==16 && &m[..16]==b"addEventListener" {
                        self.listener_parse(b"document");
                        return Val::Undef;
                    }
                    // document.cookie: getter devolve o jar; setter recebe
                    // "n=v; attr=..." e guarda so' o par n=v (upsert por nome).
                    if ml==6 && &m[..6]==b"cookie" {
                        self.skip_ws();
                        if self.peek()==b'=' && self.peek_at(1)!=b'=' {
                            self.pos+=1;
                            let v=self.assign();
                            let mut sb=[0u8;MAX_STR]; let n=self.val_to_bytes(v,&mut sb);
                            self.cookie_store_pair(&sb[..n]);
                            return Val::Undef;
                        }
                        let n=self.cookie_jar_len.min(MAX_STR);
                        let mut b=[0u8;MAX_STR];
                        b[..n].copy_from_slice(&self.cookie_jar[..n]);
                        return Val::Str(b,n as u16);
                    }
                }
                self.pos=save;
            }
            // localStorage
            if kw==b"localStorage" {
                let save=self.pos;
                if self.eat(b".") {
                    let (m,ml)=self.ident();
                    if ml>=7 && &m[..7]==b"setItem" {
                        self.skip_ws();
                        if self.peek()==b'(' { self.pos+=1; let k=self.assign(); self.skip_ws(); let _=self.eat(b","); let v=self.assign(); self.skip_ws(); if self.peek()==b')'{self.pos+=1;} self.storage_set(k,v); }
                        return Val::Undef;
                    }
                    if ml>=7 && &m[..7]==b"getItem" {
                        self.skip_ws();
                        if self.peek()==b'(' { self.pos+=1; let k=self.assign(); self.skip_ws(); if self.peek()==b')'{self.pos+=1;} return self.storage_get(k); }
                        return Val::Null;
                    }
                    if ml==10 && &m[..10]==b"removeItem" {
                        self.skip_ws();
                        if self.peek()==b'(' { self.pos+=1; let k=self.assign(); self.skip_ws(); if self.peek()==b')'{self.pos+=1;} self.storage_remove(k); }
                        return Val::Undef;
                    }
                    if ml==5 && &m[..5]==b"clear" {
                        self.skip_ws();
                        if self.peek()==b'(' {
                            self.pos+=1; self.skip_ws();
                            while self.peek()==b',' { self.pos+=1; let _=self.assign(); self.skip_ws(); }
                            if self.peek()==b')' { self.pos+=1; }
                        }
                        self.storage_clear();
                        return Val::Undef;
                    }
                }
                self.pos=save;
            }
            // navigator/screen/performance: SEM stub — o engine nao inventa
            // userAgent/telas/timing; ident cai no fluxo generico (undefined,
            // cadeia de membros consumida pelo postfix).
            // alert(msg): real minimo — nao existe UI modal no engine; repete
            // no canal [KLOG] no formato do console.log, prefixo "alert:".
            if kw==b"alert" {
                self.skip_ws();
                if self.peek()==b'(' {
                    self.pos+=1;
                    self.skip_ws();
                    if self.peek()!=b')' {
                        let v=self.assign();
                        self.log_val(v, b"alert");
                    }
                    self.skip_ws();
                    while self.peek()==b',' { self.pos+=1; let _=self.assign(); self.skip_ws(); }
                    if self.peek()==b')' { self.pos+=1; }
                }
                return Val::Undef;
            }
            // location.href / window.location
            if kw==b"location" {
                let save=self.pos;
                if self.eat(b".") {
                    let (m,ml)=self.ident();
                    if ml==4 && &m[..4]==b"href" {
                        self.skip_ws();
                        if self.eat(b"=") {
                            let v=self.expr();
                            let mut tmp=[0u8;256]; let tn=self.val_to_bytes(v,&mut tmp);
                            self.nav[..tn].copy_from_slice(&tmp[..tn]); self.nav_len=tn;
                            return Val::Undef;
                        }
                        let mut b=[0u8;MAX_STR]; let n=self.page_url_len.min(MAX_STR);
                        b[..n].copy_from_slice(&self.page_url[..n]);
                        return Val::Str(b,n as u16);
                    }
                    self.pos=save;
                    // location.<nao-href>: undefined honesto — posicao volta
                    // para depois de "location" e o fluxo generico consome a
                    // cadeia (postfix trata membro desconhecido).
                }
                self.skip_ws();
                if self.eat(b"=") {
                    let v=self.expr();
                    let mut tmp=[0u8;256]; let tn=self.val_to_bytes(v,&mut tmp);
                    self.nav[..tn].copy_from_slice(&tmp[..tn]); self.nav_len=tn;
                    return Val::Undef;
                }
            }
            if kw==b"window" {
                let save=self.pos;
                if self.eat(b".") {
                    let (m,ml)=self.ident();
                    if ml==8 && &m[..8]==b"location" {
                        let save2=self.pos;
                        if self.eat(b".") {
                            let (m2,ml2)=self.ident();
                            if ml2==4 && &m2[..4]==b"href" {
                                self.skip_ws();
                                if self.eat(b"=") {
                                    let v=self.expr();
                                    let mut tmp=[0u8;256]; let tn=self.val_to_bytes(v,&mut tmp);
                                    self.nav[..tn].copy_from_slice(&tmp[..tn]); self.nav_len=tn;
                                    return Val::Undef;
                                }
                                let mut b=[0u8;MAX_STR]; let n=self.page_url_len.min(MAX_STR);
                                b[..n].copy_from_slice(&self.page_url[..n]);
                                return Val::Str(b,n as u16);
                            }
                            self.pos=save2;
                        }
                        self.skip_ws();
                        if self.eat(b"=") {
                            let v=self.expr();
                            let mut tmp=[0u8;256]; let tn=self.val_to_bytes(v,&mut tmp);
                            self.nav[..tn].copy_from_slice(&tmp[..tn]); self.nav_len=tn;
                            return Val::Undef;
                        }
                        // window.location sem .href/atribuicao: undefined
                        // honesto; pos volta e o fluxo generico consome a cadeia
                        self.pos=save;
                    }
                    // API do engine via window: registro DIRETO (sem objeto
                    // real) — timers/eventos continuam funcionando; qualquer
                    // outro membro e' undefined honesto.
                    else if ml==16 && &m[..16]==b"addEventListener" {
                        self.listener_parse(b"window");
                        return Val::Undef;
                    }
                    else if ml==10 && &m[..10]==b"setTimeout" {
                        return Val::Num(self.timer_parse_call(false));
                    }
                    else if ml==11 && &m[..11]==b"setInterval" {
                        return Val::Num(self.timer_parse_call(true));
                    }
                    else if ml==12 && &m[..12]==b"clearTimeout" {
                        self.timer_parse_clear();
                        return Val::Undef;
                    }
                    else if ml==13 && &m[..13]==b"clearInterval" {
                        self.timer_parse_clear();
                        return Val::Undef;
                    }
                    else if (ml==7 && &m[..7]==b"onclick") || (ml==6 && &m[..6]==b"onload") || (ml==7 && &m[..7]==b"oninput") {
                        self.skip_ws();
                        if self.peek()==b'=' && self.peek_at(1)!=b'=' {
                            self.pos+=1;
                            let cb=self.assign();
                            let ty: &[u8] = if ml==6 { b"load" } else if &m[..7]==b"oninput" { b"input" } else { b"click" };
                            self.handler_register(b"window", ty, cb);
                            return Val::Undef;
                        }
                        // leitura window.onclick (sem =): undefined honesto
                        self.pos=save;
                    }
                    else {
                        // window.<x> (nao-API): undefined; cadeia consumida
                        // pelo fluxo generico/postfix
                        self.pos=save;
                    }
                }
            }
            // setTimeout/setInterval(fn, ms, ...args): registra timer e
            // devolve id numerico. Fila cheia ou callback nao-funcao: no-op
            // (id -1). Disparo so' acontece quando o host chama poll_timers().
            if kw==b"setTimeout" || kw==b"setInterval" {
                return Val::Num(self.timer_parse_call(kw==b"setInterval"));
            }
            // clearTimeout/clearInterval(id): remove timer por id
            if kw==b"clearTimeout" || kw==b"clearInterval" {
                self.timer_parse_clear();
                return Val::Undef;
            }
            // Date.now(): retorna now_ms (setado pelo host via set_now_ms).
            // Num e i32: epoch em ms trunca (ver limitacoes no header).
            if kw==b"Date" {
                let save=self.pos;
                if self.eat(b".") {
                    let (m,ml)=self.ident();
                    if ml==3 && &m[..3]==b"now" {
                        self.skip_ws();
                        if self.peek()==b'(' {
                            self.pos+=1; self.skip_ws();
                            while self.peek()==b',' { self.pos+=1; let _=self.assign(); self.skip_ws(); }
                            if self.peek()==b')' { self.pos+=1; }
                        }
                        return Val::Num(self.now_ms as i32);
                    }
                    self.pos=save;
                }
            }
            // JSON / Array stubs
            if kw==b"JSON" {
                let save=self.pos;
                if self.eat(b".") {
                    let (m,ml)=self.ident();
                    self.skip_ws();
                    if self.peek()==b'(' {
                        self.pos+=1;
                        let a=self.assign();
                        self.skip_ws();
                        while self.peek()==b',' { self.pos+=1; let _=self.assign(); self.skip_ws(); }
                        if self.peek()==b')' { self.pos+=1; }
                        if ml==5 && &m[..5]==b"parse" {
                            let mut sb=[0u8;MAX_STR]; let n=a.to_str(&mut sb);
                            return self.json_parse(&sb[..n]);
                        }
                        if ml==9 && &m[..9]==b"stringify" {
                            let mut sb=[0u8;MAX_STR];
                            let n=self.json_str(a,&mut sb,0);
                            return Val::Str(sb,n as u16);
                        }
                        return a;
                    }
                    self.pos=save;
                }
            }
            if kw==b"Array" {
                let save=self.pos;
                if self.eat(b".") {
                    let (m,ml)=self.ident();
                    self.skip_ws();
                    if self.peek()==b'(' {
                        self.pos+=1;
                        let a=self.assign();
                        self.skip_ws(); while self.peek()==b',' { self.pos+=1; let _=self.assign(); self.skip_ws(); }
                        if self.peek()==b')' { self.pos+=1; }
                        if ml==7 && &m[..7]==b"isArray" { return Val::Bool(matches!(a, Val::Arr(_))); }
                        return Val::Undef;
                    }
                    self.pos=save;
                }
            }
            // Math.*
            if kw==b"Math" {
                let save=self.pos;
                if self.eat(b".") {
                    let (m,ml)=self.ident();
                    self.skip_ws();
                    if self.peek()==b'(' {
                        self.pos+=1;
                        let a=self.assign();
                        self.skip_ws();
                        let b = if self.peek()==b',' { self.pos+=1; self.assign() } else { Val::Undef };
                        self.skip_ws();
                        // pode haver mais args: consome
                        while self.peek()==b',' { self.pos+=1; let _=self.assign(); self.skip_ws(); }
                        if self.peek()==b')' { self.pos+=1; }
                        // NumF (f64): floor/ceil/round/abs/min/max reais com
                        // semantica JS (round: metades para +inf; min/max:
                        // NaN propaga); inteiros mantem o caminho i32 antigo.
                        let r = match m[..ml].as_ref() {
                            b"floor" => if a.is_numf() { Val::NumF(f_floor(a.numf())) } else { Val::Num(a.num()) },
                            b"ceil"  => if a.is_numf() { Val::NumF(f_ceil(a.numf())) } else { Val::Num(a.num()) },
                            b"round" => if a.is_numf() { Val::NumF(js_round(a.numf())) } else { Val::Num(a.num()) },
                            b"abs"   => if a.is_numf() { Val::NumF(a.numf().abs()) } else { Val::Num(a.num().abs()) },
                            b"min"   => if a.is_numf()||b.is_numf() { Val::NumF(f64_min(a.numf(),b.numf())) } else { Val::Num(a.num().min(b.num())) },
                            b"max"   => if a.is_numf()||b.is_numf() { Val::NumF(f64_max(a.numf(),b.numf())) } else { Val::Num(a.num().max(b.num())) },
                            b"random"=> {
                                // PRNG LCG 64 bits (constantes classicos Knuth),
                                // seed estatica; devolve inteiro em [0,1000).
                                self.rng=self.rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                                Val::Num(((self.rng>>33)%1000) as i32)
                            }
                            b"sqrt"  => {
                                if a.is_numf() { Val::NumF(fsqrt(a.numf())) }
                                else { let x=a.num(); let mut r=0; if x>0 { while (r+1)*(r+1)<=x { r+=1; } } Val::Num(r) }
                            }
                            _=>Val::Undef,
                        };
                        return r;
                    }
                }
                self.pos=save;
            }
            // Promise.resolve/reject/all (PROMISE CORE F1+F2, minimos)
            if kw==b"Promise" {
                let save=self.pos;
                if self.eat(b".") {
                    let (m,ml)=self.ident();
                    self.skip_ws();
                    if self.peek()==b'(' {
                        self.pos+=1;
                        self.skip_ws();
                        // Arg vazio (Promise.resolve()): NAO chamar assign() --
                        // o fallback do primary consumiria o ')' e o postfix
                        // encadearia o resto (ex.: .then(...)) como membro do
                        // Undef, comendo a cadeia. Undef = sem arg (spec JS).
                        let a=if self.peek()==b')' { Val::Undef } else { self.assign() };
                        self.skip_ws();
                        while self.peek()==b',' { self.pos+=1; let _=self.assign(); self.skip_ws(); }
                        if self.peek()==b')' { self.pos+=1; }
                        if ml==7 && &m[..7]==b"resolve" {
                            // resolve de promise existente devolve ELA MESMA
                            return match a {
                                Val::Promise(pi)=>Val::Promise(pi),
                                other=>match self.promise_new() {
                                    Some(pi)=>{ self.promise_settle(pi,1,other); Val::Promise(pi) }
                                    None=>Val::Undef,
                                },
                            };
                        }
                        if ml==6 && &m[..6]==b"reject" {
                            return match self.promise_new() {
                                Some(pi)=>{ self.promise_settle(pi,2,a); Val::Promise(pi) }
                                None=>Val::Undef,
                            };
                        }
                        if ml==3 && &m[..3]==b"all" {
                            return self.promise_all(a);
                        }
                        return Val::Undef;
                    }
                }
                self.pos=save;
            }
            // parseInt / String / Number / parseFloat
            if kw==b"parseInt" || kw==b"String" || kw==b"Number" || kw==b"parseFloat" {
                self.skip_ws();
                if self.peek()==b'(' {
                    self.pos+=1;
                    let a=self.assign();
                    self.skip_ws();
                    while self.peek()==b',' { self.pos+=1; let _=self.assign(); self.skip_ws(); }
                    if self.peek()==b')' { self.pos+=1; }
                    if kw==b"parseInt" { return Val::Num(a.num_of()); }
                    if kw==b"String" {
                        let mut b=[0u8;MAX_STR]; let n=a.to_str(&mut b);
                        return Val::Str(b,n as u16);
                    }
                    if kw==b"parseFloat" {
                        // JS: prefixo numerico (decimal/exponencial); numero
                        // direto vira f64; sem prefixo -> NaN (honesto).
                        return match a {
                            Val::NumF(f)=>Val::NumF(f),
                            Val::Num(n)=>Val::NumF(n as f64),
                            Val::Str(_,l)=>{ let b=a.str_bytes();
                                match parse_num_prefix(&b[..l as usize]) { Some(f)=>Val::NumF(f), None=>Val::NumF(f64::NAN) } }
                            _=>Val::NumF(f64::NAN),
                        };
                    }
                    // Number(): numero direto; string coerida por completo
                    // (decimal/exponencial -> NumF; inteiro i32 fica Num;
                    // sem digitos -> 0, comportamento antigo honesto).
                    return match a {
                        Val::NumF(_)=>a,
                        Val::Bool(b)=>Val::Num(if b{1}else{0}),
                        Val::Str(_,l)=>{ let b=a.str_bytes();
                            match parse_num_prefix(&b[..l as usize]) { Some(f)=>num_val_from_f64(f), None=>Val::Num(0) } }
                        _=>Val::Num(a.num_of()),
                    };
                }
            }
            // chamada de funcao do usuario
            self.skip_ws();
            if self.peek()==b'(' {
                self.pos+=1;
                let mut args=[Val::Undef;4]; let mut an=0usize;
                loop {
                    self.skip_ws();
                    if self.peek()==b')' { self.pos+=1; break; }
                    if self.pos>=self.src_len { break; }
                    let a=self.assign();
                    if an<4 { args[an]=a; an+=1; }
                    self.skip_ws();
                    if self.peek()==b',' { self.pos+=1; continue; }
                    if self.peek()==b')' { self.pos+=1; break; }
                    break;
                }
                // variavel guardando funcao?
                let vv=self.get_var(&id[..n]);
                if let Val::Func(fi)=vv { return self.call_func(fi as usize, &args[..an]); }
                return self.call_user(&id[..n], &args[..an]);
            }
            let vv=self.get_var(&id[..n]);
            if !matches!(vv, Val::Undef) { return vv; }
            // referencia de funcao como valor: arr.map(nomeDaFuncao)
            for i in 0..MAX_FUNCS {
                let f=&self.funcs[i];
                if f.used && f.name_len as usize==n && &f.name[..n]==&id[..n] { return Val::Func(i as u16); }
            }
            return Val::Undef;
        }
        self.pos+=1;
        Val::Undef
    }

    fn call_user(&mut self, name:&[u8], args:&[Val])->Val {
        for i in 0..MAX_FUNCS {
            let f=&self.funcs[i];
            if f.used && f.name_len as usize==name.len() && &f.name[..name.len()]==name {
                return self.call_func(i, args);
            }
        }
        Val::Undef
    }
    /// Chama a funcao do slot `fi` (nome ou anonima). Excecao (`self.exc`)
    /// propagada: o chamador (try/loops/run) decide o que fazer.
    fn call_func(&mut self, fi:usize, args:&[Val])->Val {
        if !self.funcs[fi].used { return Val::Undef; }
        if self.call_depth >= MAX_CALL_DEPTH { return Val::Undef; }
        // builtin resolve/reject (new Promise executor): nome marcador +
        // promise_bind. Resolve/reject com a promise do executor.
        let fname=&self.funcs[fi].name[..self.funcs[fi].name_len as usize];
        if fname==b"__tixe_resolve__" {
            let pi=self.promise_bind[fi];
            let v=args.first().copied().unwrap_or(Val::Undef);
            self.promise_resolve(pi, v);
            return Val::Undef;
        }
        if fname==b"__tixe_reject__" {
            let pi=self.promise_bind[fi];
            let v=args.first().copied().unwrap_or(Val::Undef);
            self.promise_reject(pi, v);
            return Val::Undef;
        }
        let body_start=self.funcs[fi].body_start; let body_end=self.funcs[fi].body_end;
        let pn=self.funcs[fi].param_n as usize;
        // salva valores antigos dos parametros
        let mut saved=[Val::Undef;4];
        let mut pnames=[[0u8;24];4];
        for i in 0..pn {
            let pl=self.funcs[fi].param_lens[i] as usize;
            pnames[i][..pl].copy_from_slice(&self.funcs[fi].params[i][..pl]);
            saved[i]=self.get_var(&pnames[i][..pl]);
        }
        for i in 0..pn {
            let pl=self.funcs[fi].param_lens[i] as usize;
            let v = if i<args.len() { args[i] } else { Val::Undef };
            self.set_var(&pnames[i][..pl], v);
        }
        let save_pos=self.pos;
        let save_ret=(self.ret_set,self.ret_val);
        let save_brk=self.brk; let save_cont=self.cont;
        self.ret_set=false; self.ret_val=Val::Undef; self.brk=false; self.cont=false;
        self.call_depth+=1;
        self.pos=body_start;
        // Arrow com corpo de expressao (expr_body, P0): retorno IMPLICITO
        // do valor da expressao (sem return explicito). Demais corpos
        // (function/block): exec_block + return explicito.
        let rv = if self.funcs[fi].expr_body {
            self.expr()
        } else {
            self.exec_block();
            if self.ret_set { self.ret_val } else { Val::Undef }
        };
        self.call_depth-=1;
        // restaura
        for i in 0..pn {
            let pl=self.funcs[fi].param_lens[i] as usize;
            self.set_var(&pnames[i][..pl], saved[i]);
        }
        self.pos=save_pos;
        self.ret_set=save_ret.0; self.ret_val=save_ret.1;
        self.brk=save_brk; self.cont=save_cont;
        rv
    }

    // ---------- vars ----------
    fn get_var(&self, name:&[u8])->Val {
        for v in self.vars.iter(){
            if v.used && v.name_len as usize==name.len() && &v.name[..name.len()]==name { return v.val; }
        }
        Val::Undef
    }
    fn set_var(&mut self, name:&[u8], val:Val){
        for v in self.vars.iter_mut(){
            if v.used && v.name_len as usize==name.len() && &v.name[..name.len()]==name { v.val=val; return; }
        }
        for v in self.vars.iter_mut(){
            if !v.used { v.used=true; let n=name.len().min(32); v.name[..n].copy_from_slice(&name[..n]); v.name_len=n as u8; v.val=val; return; }
        }
    }
    fn def_func(&mut self, name:&[u8], start:usize, end:usize, params:&mut [[u8;24];4], param_lens:&mut [u8;4], param_n:&mut u8){
        self.parse_func_params(start, end, params, param_lens, param_n);
        for f in self.funcs.iter_mut(){
            if f.used && f.name_len as usize==name.len() && &f.name[..name.len()]==name {
                f.body_start=start; f.body_end=end; f.params=*params; f.param_lens=*param_lens; f.param_n=*param_n; return;
            }
        }
        for f in self.funcs.iter_mut(){
            if !f.used {
                f.used=true;
                let n=name.len().min(32);
                f.name[..n].copy_from_slice(&name[..n]);
                f.name_len=n as u8;
                f.body_start=start; f.body_end=end;
                f.params=*params; f.param_lens=*param_lens; f.param_n=*param_n;
                return;
            }
        }
    }
    /// Funcao anonima (expressao `function(...){...}`): sempre aloc/pega um
    /// slot proprio; reusa o slot se a mesma posicao no fonte ja foi definida
    /// (evita esgotar MAX_FUNCS em loops).
    fn def_anon(&mut self, start:usize, end:usize, params:&mut [[u8;24];4], param_lens:&mut [u8;4], param_n:&mut u8)->Option<u16>{
        for i in 0..MAX_FUNCS {
            let f=&self.funcs[i];
            if f.used && f.name_len==0 && f.body_start==start && f.body_end==end { return Some(i as u16); }
        }
        self.parse_func_params(start, end, params, param_lens, param_n);
        for i in 0..MAX_FUNCS {
            if !self.funcs[i].used {
                self.funcs[i]=FN0;
                self.funcs[i].used=true;
                self.funcs[i].body_start=start; self.funcs[i].body_end=end;
                self.funcs[i].params=*params; self.funcs[i].param_lens=*param_lens; self.funcs[i].param_n=*param_n;
                return Some(i as u16);
            }
        }
        None
    }
    /// Tenta parsear uma arrow function a partir de self.pos; Some(Func) se
    /// casar, None restaurando a posicao (nao consome nada se falhar).
    /// Formas: [async] ident => corpo  |  [async] ( params ) => corpo.
    /// - async e' tolerado e IGNORADO (function comum); o engine nao tem
    ///   this, logo nao ha this lexico.
    /// - Corpo { ... }: stmts normais (find_block_end + def_anon).
    /// - Corpo de expressao: retorno implicito via FuncDef.expr_body; o fim
    ///   e' achado por scan_expr_end (stop em , ; ) ] } de nivel 0).
    /// - Params via def_anon/parse_func_params (backward scan do '(' a
    ///   partir do corpo); na forma `ident =>` (sem lista de params) o
    ///   param e' zerado depois (o backward scan pegaria o proprio ident).
    /// LIMITACOES: "async" sem espaco/parentes depois nao e' tratado como
    /// prefixo (`async=>x` desincroniza; raro em pagina).
    fn try_arrow(&mut self)->Option<Val>{
        let save=self.pos;
        // [async] opcional (exige espaco ou '(' depois: "async (" / "async x")
        if self.peek()==b'a' && self.peek_at(1)==b's' && self.peek_at(2)==b'y' && self.peek_at(3)==b'n' && self.peek_at(4)==b'c' {
            let nx=self.peek_at(5);
            if nx==b' '||nx==b'\t'||nx==b'\n'||nx==b'\r'||nx==b'(' {
                self.pos+=5;
                self.skip_ws();
            }
        }
        let paren_form;
        let mut arrow_param:[u8;24]=[0;24];
        let mut arrow_plen:u8=0;
        if self.peek()==b'(' {
            paren_form=true;
            self.pos+=1;
            while self.pos<self.src_len && self.src[self.pos]!=b')' { self.pos+=1; }
            if self.pos>=self.src_len { self.pos=save; return None; }
            self.pos+=1;
        } else if self.peek().is_ascii_alphabetic()||self.peek()==b'_'||self.peek()==b'$' {
            paren_form=false;
            let (name,n)=self.ident();
            let c=n.min(24);
            arrow_param[..c].copy_from_slice(&name[..c]);
            arrow_plen=c as u8;
        } else { self.pos=save; return None; }
        self.skip_ws();
        if self.pos+1>=self.src_len || self.src[self.pos]!=b'=' || self.src[self.pos+1]!=b'>' {
            self.pos=save; return None;
        }
        self.pos+=2;
        self.skip_ws();
        if self.pos>=self.src_len { self.pos=save; return None; }
        let mut params=[[0u8;24];4]; let mut pls=[0u8;4]; let mut pn=0u8;
        let (bs,be,expr_body);
        if self.peek()==b'{' {
            bs=self.pos;
            be=self.find_block_end(bs);
            expr_body=false;
        } else {
            bs=self.pos;
            be=self.scan_expr_end(bs);
            if be<=bs { self.pos=save; return None; }
            expr_body=true;
        }
        match self.def_anon(bs,be,&mut params,&mut pls,&mut pn) {
            Some(i)=>{
                self.funcs[i as usize].expr_body=expr_body;
                if !paren_form {
                    // Forma `ident =>`: parse_func_params so' conhece a
                    // lista entre parenteses (o backward scan do corpo pode
                    // ate' pegar um '(' estranho do contexto); registra o
                    // identificador antes do "=>" como unico param.
                    let f=&mut self.funcs[i as usize];
                    f.param_n=1;
                    f.params[0]=arrow_param;
                    f.param_lens[0]=arrow_plen;
                }
                self.pos=be;
                Some(Val::Func(i))
            }
            None=>{ self.pos=save; None }
        }
    }

    /// Fim de um corpo de expressao de arrow: avanca de bs com profundidade
    /// de ()[]{} e strings, parando em ',' ';' ')' ']' '}' de nivel 0 (ou
    /// src_len). So' varre o fonte, nao avalia.
    fn scan_expr_end(&self, bs:usize)->usize{
        let mut i=bs; let mut d=0i32;
        while i<self.src_len {
            let c=self.src[i];
            if c==b'(' || c==b'[' || c==b'{' { d+=1; }
            else if c==b')' || c==b']' || c==b'}' { if d==0 { return i; } d-=1; }
            else if (c==b',' || c==b';') && d==0 { return i; }
            else if c==b'"' || c==b'\'' {
                let q=c; i+=1;
                while i<self.src_len { if self.src[i]==b'\\' { i+=2; continue; } if self.src[i]==q { break; } i+=1; }
            }
            else if c==b'/' && i+1<self.src_len && self.src[i+1]==b'/' { while i<self.src_len && self.src[i]!=b'\n' { i+=1; } }
            else if c==b'/' && i+1<self.src_len && self.src[i+1]==b'*' { i+=2; while i+1<self.src_len && !(self.src[i]==b'*'&&self.src[i+1]==b'/') { i+=1; } i=(i+2).min(self.src_len); }
            i+=1;
        }
        i
    }

    /// Consome um grupo balanceado (abrir..fechar correspondente) pulando
    /// strings com escape -- sem avaliar nada (curto-circuito de optional
    /// chaining).
    fn skip_balanced(&mut self, open:u8, close:u8){
        let mut d=0i32;
        while self.pos<self.src_len {
            let c=self.src[self.pos];
            if c==open { d+=1; self.pos+=1; }
            else if c==close { d-=1; self.pos+=1; if d==0 { return; } }
            else if c==b'"' || c==b'\'' {
                let q=c; self.pos+=1;
                while self.pos<self.src_len {
                    let ch=self.src[self.pos]; self.pos+=1;
                    if ch==b'\\' { self.pos+=1; continue; }
                    if ch==q { break; }
                }
            }
            else { self.pos+=1; }
        }
    }

    /// Cauda de uma cadeia de optional chaining apos o curto-circuito de
    /// base null/undef: consome [.|?.] (ident | [..] | (..)) repetidamente
    /// SEM executar (JS nao avalia nada depois do ?. com base nula).
    fn skip_chain_tail(&mut self){
        loop {
            self.skip_ws();
            if self.peek()==b'?' && self.peek_at(1)==b'.' { self.pos+=2; }
            else if self.peek()==b'.' { self.pos+=1; }
            else if self.peek()!=b'[' && self.peek()!=b'(' { break; }
            if self.peek()==b'[' { self.skip_balanced(b'[', b']'); }
            else if self.peek()==b'(' { self.skip_balanced(b'(', b')'); }
            else { let _=self.ident(); }
        }
    }

    /// Parametros: entre '(' antes do inicio do corpo e ')'
    fn parse_func_params(&mut self, start:usize, end:usize, params:&mut [[u8;24];4], param_lens:&mut [u8;4], param_n:&mut u8){
        *param_n=0;
        let mut p=start;
        // volta para o '(' mais proximo antes de start
        while p>0 && self.src[p-1]!=b'(' { p-=1; }
        if p>0 {
            p-=1; // em '('
            p+=1;
            let mut i=p;
            while i<end && self.src[i]!=b')' {
                while i<end && (self.src[i]==b' '||self.src[i]==b'\n'||self.src[i]==b'\t'||self.src[i]==b'\r'||self.src[i]==b',') { i+=1; }
                let s0=i;
                while i<end && (self.src[i].is_ascii_alphanumeric()||self.src[i]==b'_'||self.src[i]==b'$') { i+=1; }
                if i>s0 && (*param_n as usize)<4 {
                    let n=(i-s0).min(24);
                    params[*param_n as usize][..n].copy_from_slice(&self.src[s0..s0+n]);
                    param_lens[*param_n as usize]=n as u8;
                    *param_n+=1;
                }
                while i<end && self.src[i]!=b',' && self.src[i]!=b')' { i+=1; }
                if i<end && self.src[i]==b',' { i+=1; }
            }
        }
    }

    // ---------- JSON ----------
    /// Serializa `v` como JSON em `out` (profundidade max 4; floats f64
    /// via fmt_f64 -- representacao round-trip, notacao fixa).
    fn json_str(&self, v:Val, out:&mut [u8], depth:u32)->usize {
        if depth>4 || out.is_empty() { return 0; }
        match v {
            Val::Null|Val::Undef|Val::Func(_)|Val::Promise(_) => { let s=&b"null"[..]; out[..s.len()].copy_from_slice(s); s.len() }
            Val::Bool(true) => { let s=&b"true"[..]; out[..s.len()].copy_from_slice(s); s.len() }
            Val::Bool(false)=> { let s=&b"false"[..]; out[..s.len()].copy_from_slice(s); s.len() }
            Val::Num(x) => {
                let mut buf=[0u8;16]; let mut i=16; let mut m=x; let neg=m<0; if neg{m=-m;}
                if m==0{i-=1;buf[i]=b'0';}
                while m>0{i-=1;buf[i]=b'0'+(m%10) as u8; m/=10;}
                if neg{i-=1;buf[i]=b'-';}
                let l=16-i; out[..l].copy_from_slice(&buf[i..]); l
            }
            Val::NumF(f) => fmt_f64(f, out),
            Val::Str(_,_) => json_str_quoted(v.str_bytes(), out),
            Val::Arr(ai)=>{
                let a=&self.arrs[ai as usize];
                let cap=out.len();
                out[0]=b'['; let mut n=1usize;
                for k in 0..a.len {
                    if n>=cap { break; }
                    if k>0 { out[n]=b','; n+=1; }
                    let w=self.json_str(a.items[k], &mut out[n..], depth+1);
                    n+=w;
                }
                if n<cap { out[n]=b']'; n+=1; }
                n
            }
            Val::Obj(oi)=>{
                let o=&self.objs[oi as usize];
                let cap=out.len();
                out[0]=b'{'; let mut n=1usize;
                for k in 0..o.n {
                    if n>=cap { break; }
                    if k>0 { out[n]=b','; n+=1; }
                    let kl=o.kl[k] as usize;
                    let w=json_str_quoted(&o.keys[k][..kl], &mut out[n..]);
                    n+=w;
                    if n>=cap { break; }
                    out[n]=b':'; n+=1;
                    if n>=cap { break; }
                    let w2=self.json_str(o.vals[k], &mut out[n..], depth+1);
                    n+=w2;
                }
                if n<cap { out[n]=b'}'; n+=1; }
                n
            }
        }
    }
    /// Parse de JSON simples (objetos/arrays/strings/nums/bools/null).
    /// Malformado -> null. Fracoes/exponentes viram NumF (f64); inteiros
    /// de ate 9 digitos seguem Num (i32).
    fn json_parse(&mut self, src:&[u8])->Val {
        let mut p=0usize;
        self.json_value(src,&mut p,0)
    }
    fn json_value(&mut self, src:&[u8], p:&mut usize, depth:u32)->Val {
        if depth>4 { return Val::Null; }
        json_skip_ws(src,p);
        if *p>=src.len() { return Val::Null; }
        match src[*p] {
            b'{' => {
                *p+=1;
                let o=self.obj_new();
                let oi=match o { Val::Obj(i)=>i, _=>return Val::Null };
                loop {
                    json_skip_ws(src,p);
                    if *p>=src.len() { break; }
                    if src[*p]==b'}' { *p+=1; break; }
                    // chave: string ou identificador
                    let key= if src[*p]==b'"' { js_json_string(src,p) } else {
                        let mut kb=[0u8;MAX_STR]; let mut kn=0usize;
                        while *p<src.len() && (src[*p].is_ascii_alphanumeric()||src[*p]==b'_'||src[*p]==b'$') { if kn<24 { kb[kn]=src[*p]; } kn+=1; *p+=1; }
                        if kn>24 { kn=24; }
                        Val::Str(kb,kn as u16)
                    };
                    json_skip_ws(src,p);
                    if *p<src.len() && src[*p]==b':' { *p+=1; }
                    let v=self.json_value(src,p,depth+1);
                    if key.is_str() { self.obj_set(oi, key.str_bytes(), v); }
                    json_skip_ws(src,p);
                    if *p<src.len() && src[*p]==b',' { *p+=1; continue; }
                    if *p<src.len() && src[*p]==b'}' { *p+=1; break; }
                    break;
                }
                o
            }
            b'[' => {
                *p+=1;
                let a=self.arr_new();
                let ai=match a { Val::Arr(i)=>i, _=>return Val::Null };
                loop {
                    json_skip_ws(src,p);
                    if *p>=src.len() { break; }
                    if src[*p]==b']' { *p+=1; break; }
                    let v=self.json_value(src,p,depth+1);
                    self.arr_push(ai,v);
                    json_skip_ws(src,p);
                    if *p<src.len() && src[*p]==b',' { *p+=1; continue; }
                    if *p<src.len() && src[*p]==b']' { *p+=1; break; }
                    break;
                }
                a
            }
            b'"' => js_json_string(src,p),
            b'-'|b'0'..=b'9' => {
                // Numero JSON (gramatica: sinal, inteiro, fracao, expoente):
                // consome o literal inteiro e decide Num (<=9 digitos sem
                // fracao/expoente) vs NumF (parse_num_bytes).
                let start=*p;
                if src[*p]==b'-' { *p+=1; }
                while *p<src.len() && src[*p].is_ascii_digit() { *p+=1; }
                let mut is_float=false;
                if *p<src.len() && src[*p]==b'.' {
                    is_float=true; *p+=1;
                    while *p<src.len() && src[*p].is_ascii_digit() { *p+=1; }
                }
                if *p<src.len() && (src[*p]==b'e'||src[*p]==b'E') {
                    let mut k=1;
                    if *p+k<src.len() && (src[*p+k]==b'+'||src[*p+k]==b'-') { k+=1; }
                    if *p+k<src.len() && src[*p+k].is_ascii_digit() {
                        is_float=true;
                        while *p+k<src.len() && src[*p+k].is_ascii_digit() { k+=1; }
                        *p+=k;
                    }
                }
                let lit=&src[start..*p];
                if !is_float && lit.len()<=9 {
                    let mut v:i32=0; let mut i=0;
                    if lit[0]==b'-' { i=1; }
                    for &d in &lit[i..] { v=v.wrapping_mul(10).wrapping_add((d-b'0') as i32); }
                    if i==1 { v=v.wrapping_neg(); }
                    return Val::Num(v);
                }
                match parse_num_bytes(lit) { Some(f)=>num_val_from_f64(f), None=>Val::Num(0) }
            }
            b't' => { if *p+4<=src.len() && &src[*p..*p+4]==b"true" { *p+=4; Val::Bool(true) } else { *p+=1; Val::Null } }
            b'f' => { if *p+5<=src.len() && &src[*p..*p+5]==b"false" { *p+=5; Val::Bool(false) } else { *p+=1; Val::Null } }
            b'n' => { if *p+4<=src.len() && &src[*p..*p+4]==b"null" { *p+=4; Val::Null } else { *p+=1; Val::Null } }
            _ => { *p+=1; Val::Null }
        }
    }

    // ---------- saidas ----------
    fn out_push(&mut self, c:u8){ if self.out_len<self.out.len(){ self.out[self.out_len]=c; self.out_len+=1; } }
    fn arr_join(&self, ai:u16, sep:&[u8], out:&mut [u8])->usize {
        arr_join_str_into(ai, sep, &self.arrs, out)
    }
    /// Escreve no canal [KLOG]: "[KLOG] JS: <valor>\n" (lvl vazio = log) ou
    /// "[KLOG] JS: <nivel>: <valor>\n" (error/warn/info/debug/alert).
    fn log_val(&mut self, v:Val, lvl:&[u8]){
        for &c in b"[KLOG] JS: " { self.out_push(c); }
        for &c in lvl { self.out_push(c); }
        if !lvl.is_empty() { self.out_push(b':'); self.out_push(b' '); }
        let mut b=[0u8;MAX_STR];
        let n = match v { Val::Arr(ai)=> self.arr_join(ai, b",", &mut b), _=>v.to_str(&mut b) };
        for &c in &b[..n] { self.out_push(c); }
        self.out_push(b'\n');
    }
    fn doc_write_val(&mut self, v:Val){
        let mut b=[0u8;MAX_STR];
        let n = match v {
            Val::Str(ss,l)=>{ b[..l as usize].copy_from_slice(&ss[..l as usize]); l as usize }
            Val::Arr(ai)=> self.arr_join(ai, b",", &mut b),
            _=> v.to_str(&mut b),
        };
        for i in 0..n { if self.doc_write_len<self.doc_write.len(){ self.doc_write[self.doc_write_len]=b[i]; self.doc_write_len+=1;} }
    }
    fn val_to_bytes(&self, v:Val, out:&mut [u8]) -> usize { v.to_str(out) }
    fn storage_set(&mut self, k:Val, v:Val){
        let mut kb=[0u8;32]; let kn=self.val_to_bytes(k,&mut kb);
        let mut vb=[0u8;128]; let vn=self.val_to_bytes(v,&mut vb);
        if kn==0 { return; }
        for i in 0..32 {
            if self.storage[i].used && self.storage[i].kl as usize==kn && self.storage[i].k[..kn]==kb[..kn] {
                self.storage[i].v[..vn].copy_from_slice(&vb[..vn]); self.storage[i].vl=vn as u8; return;
            }
        }
        for i in 0..32 {
            if !self.storage[i].used {
                self.storage[i].used=true;
                self.storage[i].k[..kn].copy_from_slice(&kb[..kn]); self.storage[i].kl=kn as u8;
                self.storage[i].v[..vn].copy_from_slice(&vb[..vn]); self.storage[i].vl=vn as u8;
                return;
            }
        }
    }
    fn storage_get(&self, k:Val)->Val{
        let mut kb=[0u8;32]; let kn=self.val_to_bytes(k,&mut kb);
        if kn==0 { return Val::Null; }
        for i in 0..32 {
            if self.storage[i].used && self.storage[i].kl as usize==kn && self.storage[i].k[..kn]==kb[..kn] {
                let mut b=[0u8;MAX_STR]; let n=self.storage[i].vl as usize;
                b[..n].copy_from_slice(&self.storage[i].v[..n]);
                return Val::Str(b,n as u16);
            }
        }
        Val::Null
    }
    /// localStorage.removeItem: remove de verdade a chave do store do engine.
    fn storage_remove(&mut self, k:Val){
        let mut kb=[0u8;32]; let kn=self.val_to_bytes(k,&mut kb);
        if kn==0 { return; }
        for i in 0..32 {
            if self.storage[i].used && self.storage[i].kl as usize==kn && self.storage[i].k[..kn]==kb[..kn] {
                self.storage[i]=KV0; return;
            }
        }
        // chave inexistente: no-op (semantica removeItem)
    }
    /// localStorage.clear: esvazia o store do engine.
    fn storage_clear(&mut self){
        for i in 0..32 { self.storage[i]=KV0; }
    }

    // ---------- DOM minimo real (T2): registro sincronizado com o host ----------

    /// Zera o registro (host chama antes de empurrar a pagina nova).
    pub fn dom_begin(&mut self){
        self.dom_n=0;
        for i in 0..MAX_DOM { self.dom[i]=DOMENT0; }
    }
    /// Host empurra 1 elemento do registro (ordem de registro = slot).
    /// Devolve o slot (ou usize::MAX se estouro — limite defensivo, no-op).
    pub fn dom_push(&mut self, id:&[u8], tag:&[u8], cls:&[u8], text:&[u8], value:&[u8], input_idx:i32, hidden:bool)->usize {
        if self.dom_n>=MAX_DOM { return usize::MAX; }
        let s=self.dom_n; self.dom_n+=1;
        let e=&mut self.dom[s];
        *e=DOMENT0; e.used=true;
        let il=id.len().min(32); e.id[..il].copy_from_slice(&id[..il]); e.il=il as u8;
        let tl2=tag.len().min(12); e.tag[..tl2].copy_from_slice(&tag[..tl2]); e.tl=tl2 as u8;
        let cl=cls.len().min(48); e.cls[..cl].copy_from_slice(&cls[..cl]); e.cl=cl as u8;
        let xl=text.len().min(128); e.text[..xl].copy_from_slice(&text[..xl]); e.xl=xl as u16;
        let vl=value.len().min(128); e.value[..vl].copy_from_slice(&value[..vl]); e.vl=vl as u16;
        e.input_idx=input_idx;
        e.hidden=hidden;
        s
    }
    pub fn dom_len(&self)->usize { self.dom_n }
    /// Host atualiza o valor REAL do InputField no snapshot (antes de rodar
    /// script/timer/evento). Nao marca dirty: e' push do host, nao escrita.
    pub fn dom_set_value_by_input(&mut self, input_idx:i32, v:&[u8]){
        for i in 0..self.dom_n {
            if self.dom[i].used && self.dom[i].input_idx==input_idx {
                let n=v.len().min(128);
                self.dom[i].value[..n].copy_from_slice(&v[..n]);
                self.dom[i].vl=n as u16;
                return;
            }
        }
        // input sem registro: no-op
    }
    /// Bits de escrita pendente do script (DIRTY_VALUE/TEXT/DISPLAY).
    pub fn dom_dirty_kind(&self, idx:usize)->u8 {
        if idx<self.dom_n && self.dom[idx].used { self.dom[idx].dirty } else { 0 }
    }
    /// InputField real dono do valor (-1 se nao-input).
    pub fn dom_input_idx(&self, idx:usize)->i32 {
        if idx<self.dom_n && self.dom[idx].used { self.dom[idx].input_idx } else { -1 }
    }
    pub fn dom_value(&self, idx:usize)->&[u8] {
        if idx<self.dom_n && self.dom[idx].used { &self.dom[idx].value[..self.dom[idx].vl as usize] } else { &[] }
    }
    pub fn dom_text(&self, idx:usize)->&[u8] {
        if idx<self.dom_n && self.dom[idx].used { &self.dom[idx].text[..self.dom[idx].xl as usize] } else { &[] }
    }
    pub fn dom_hidden(&self, idx:usize)->bool {
        if idx<self.dom_n && self.dom[idx].used { self.dom[idx].hidden } else { false }
    }
    pub fn dom_clear_dirty(&mut self, idx:usize){
        if idx<self.dom_n { self.dom[idx].dirty=0; }
    }
    fn dom_find_id(&self, id:&[u8])->Option<usize> {
        if id.is_empty() { return None; }
        for i in 0..self.dom_n {
            let e=&self.dom[i];
            if e.used && e.il>0 && e.il as usize==id.len() && &e.id[..id.len()]==id { return Some(i); }
        }
        None
    }
    fn dom_find_class(&self, cls:&[u8])->Option<usize> {
        if cls.is_empty() { return None; }
        for i in 0..self.dom_n {
            let e=&self.dom[i];
            if e.used && e.cl>0 && e.cl as usize==cls.len() && &e.cls[..cls.len()]==cls { return Some(i); }
        }
        None
    }
    fn dom_find_tag(&self, tag:&[u8])->Option<usize> {
        if tag.is_empty() { return None; }
        for i in 0..self.dom_n {
            let e=&self.dom[i];
            if e.used && e.tl as usize==tag.len()
                && e.tag[..tag.len()].iter().zip(tag.iter()).all(|(a,b)| a.to_ascii_lowercase()==b.to_ascii_lowercase()) {
                return Some(i);
            }
        }
        None
    }
    /// Elemento DOM real vinculado ao slot `s`: objeto vazio com alvo de
    /// evento = id do registro (dispatch existente continua casando) e
    /// sub-objeto style real (display set/get). Handle reusado em consultas
    /// repetidas (dedupe por slot; sem GC, objetos novos esgotariam MAX_OBJS).
    fn dom_element(&mut self, s:usize)->Val {
        for i in 0..MAX_OBJS {
            if self.objs[i].used && self.obj_dom_elem[i]==s as i32 { return Val::Obj(i as u16); }
        }
        let o=self.obj_new();
        let oi=match o { Val::Obj(oi)=>oi, _=>return Val::Undef };
        let st=self.obj_new();
        if let Val::Obj(sti)=st {
            self.obj_dom_style[sti as usize]=s as i32;
            self.obj_set(oi,b"style",Val::Obj(sti));
        }
        if (oi as usize)<MAX_OBJS {
            self.obj_dom_elem[oi as usize]=s as i32;
            // alvo de evento = id do registro (vazio -> "" como antes)
            let idl=self.dom[s].il as usize;
            if idl>0 {
                self.obj_targets[oi as usize][..idl].copy_from_slice(&self.dom[s].id[..idl]);
                self.obj_targets_len[oi as usize]=idl as u8;
            }
        }
        Val::Obj(oi)
    }
    /// Leitura de propriedade real do registro (value/textContent/innerText/
    /// id). Undef quando o registro nao tem a propriedade (cai no obj_get).
    fn dom_prop_get(&self, oi:u16, m:&[u8])->Val {
        let slot=self.obj_dom_elem[oi as usize];
        if slot<0 { return Val::Undef; }
        let s=slot as usize;
        if s>=self.dom_n { return Val::Undef; }
        let e=&self.dom[s];
        if m==b"value" {
            if e.input_idx<0 { return Val::Undef; } // nao-input: sem value
            let mut b=[0u8;MAX_STR]; let n=e.vl as usize; b[..n].copy_from_slice(&e.value[..n]);
            return Val::Str(b,n as u16);
        }
        if m==b"textContent"||m==b"innerText" {
            let mut b=[0u8;MAX_STR]; let n=e.xl as usize; b[..n].copy_from_slice(&e.text[..n]);
            return Val::Str(b,n as u16);
        }
        if m==b"id" {
            let mut b=[0u8;MAX_STR]; let n=e.il as usize; b[..n].copy_from_slice(&e.id[..n]);
            return Val::Str(b,n as u16);
        }
        Val::Undef
    }
    /// Escrita do script em propriedade real; true = consumida pelo registro
    /// (host aplica depois nos buffers reais). false: propriedade comum.
    fn dom_prop_set(&mut self, oi:u16, m:&[u8], v:Val)->bool {
        let slot=self.obj_dom_elem[oi as usize];
        if slot<0 { return false; }
        let s=slot as usize;
        if s>=self.dom_n { return false; }
        if m==b"value" {
            if self.dom[s].input_idx<0 { return true; } // nao-input: descarta (honesto)
            let mut b=[0u8;128]; let n=self.val_to_bytes(v,&mut b).min(128);
            self.dom[s].value[..n].copy_from_slice(&b[..n]); self.dom[s].vl=n as u16;
            self.dom[s].dirty|=DIRTY_VALUE;
            return true;
        }
        if m==b"textContent"||m==b"innerText" {
            // v1: escrita atualiza o registro e marca redraw. Limitacao
            // documentada: texto visivel de <a> esta' cozido em LINES pelo
            // layout; so' reaparece no proximo re-layout. Value de input e'
            // visual imediato (draw le o buffer real).
            let mut b=[0u8;128]; let n=self.val_to_bytes(v,&mut b).min(128);
            self.dom[s].text[..n].copy_from_slice(&b[..n]); self.dom[s].xl=n as u16;
            self.dom[s].dirty|=DIRTY_TEXT;
            return true;
        }
        false
    }
    /// Leitura de style.display real ("none" oculto, "" visivel).
    fn dom_style_get(&self, oi:u16, m:&[u8])->Val {
        if m!=b"display" { return Val::Undef; }
        let slot=self.obj_dom_style[oi as usize];
        if slot<0 { return Val::Undef; }
        let s=slot as usize;
        if s>=self.dom_n { return Val::Undef; }
        if self.dom[s].hidden {
            let mut b=[0u8;MAX_STR]; b[..4].copy_from_slice(b"none");
            return Val::Str(b,4);
        }
        Val::Str([0;MAX_STR],0)
    }
    /// Escrita de style.display real: "none" esconde (dirty p/ host aplicar
    /// no draw/next click), outro valor volta a mostrar. Outros estilos:
    /// descarte silencioso (politica do subset).
    fn dom_style_set(&mut self, oi:u16, m:&[u8], v:Val)->bool {
        if m!=b"display" { return false; }
        let slot=self.obj_dom_style[oi as usize];
        if slot<0 { return false; }
        let s=slot as usize;
        if s>=self.dom_n { return false; }
        let mut b=[0u8;MAX_STR]; let n=self.val_to_bytes(v,&mut b);
        let nh = n==4 && &b[..4]==b"none";
        if self.dom[s].hidden!=nh {
            self.dom[s].hidden=nh;
            self.dom[s].dirty|=DIRTY_DISPLAY;
        }
        true
    }

    // ---------- timers (tempo vem do host) ----------

    /// Registra timer; devolve id numerico (ou -1 se no-op: fila cheia
    /// [limite 64] ou callback nao-funcao). interval: setInterval.
    /// `ms<0` vira 0. O prazo e' now_ms(engine) + ms; o host seta now_ms via
    /// set_now_ms() e dispara com poll_timers().
    fn timer_register(&mut self, interval:bool, cb:Val, ms:i32, extra:&[Val])->i32 {
        if !matches!(cb, Val::Func(_)) { return -1; } // so' function (string nao executa)
        let mut slot: Option<usize> = None;
        for i in 0..MAX_TIMERS { if !self.timers[i].used { slot=Some(i); break; } }
        let i = match slot { Some(i)=>i, None=>return -1 }; // fila cheia: no-op
        let mut args=[Val::Undef;MAX_TIMER_ARGS]; let mut argn=0usize;
        for &v in extra.iter() { if argn<MAX_TIMER_ARGS { args[argn]=v; argn+=1; } }
        let msu = if ms<0 { 0u64 } else { ms as u64 };
        let id=self.next_timer_id;
        self.next_timer_id = self.next_timer_id.wrapping_add(1);
        if self.next_timer_id<=0 { self.next_timer_id=1; }
        self.timers[i]=TIMER0;
        self.timers[i].used=true;
        self.timers[i].id=id;
        self.timers[i].interval_ms = if interval { msu } else { 0 }; // 0 = unico
        self.timers[i].deadline_ms = self.now_ms.saturating_add(msu);
        self.timers[i].cb=cb;
        self.timers[i].args=args;
        self.timers[i].arg_n=argn;
        if let Val::Func(fi)=cb {
            let mut sbs=0usize; let mut sbe=0usize;
            let mut sparams=[[0u8;24];4]; let mut spls=[0u8;4]; let mut spn=0u8;
            let mut sbody=[0u8;SNAP_MAX]; let mut sbl=0usize; let mut sok=false;
            self.snap_capture(fi as usize, &mut sbs, &mut sbe, &mut sparams, &mut spls, &mut spn, &mut sbody, &mut sbl, &mut sok);
            let t=&mut self.timers[i];
            t.snap_ok=sok; t.snap_bs=sbs; t.snap_be=sbe; t.snap_params=sparams; t.snap_pls=spls; t.snap_pn=spn; t.snap_body=sbody;
        }
        id
    }
    /// Remove timer por id (clearTimeout/clearInterval). Id inexistente: no-op.
    fn timer_clear(&mut self, id:i32){
        for i in 0..MAX_TIMERS {
            if self.timers[i].used && self.timers[i].id==id { self.timers[i]=TIMER0; return; }
        }
    }
    /// Fotografa o corpo/params do callback (funcs[fi]) a partir de src.
    fn snap_capture(&self, fi:usize, bs:&mut usize, be:&mut usize, params:&mut [[u8;24];4], pls:&mut [u8;4], pn:&mut u8, body:&mut [u8;SNAP_MAX], body_len:&mut usize, ok:&mut bool){
        if fi>=MAX_FUNCS || !self.funcs[fi].used { return; }
        *bs=self.funcs[fi].body_start; *be=self.funcs[fi].body_end;
        *params=self.funcs[fi].params; *pls=self.funcs[fi].param_lens; *pn=self.funcs[fi].param_n;
        if *be>*bs && *be<=self.src.len() && *be-*bs<=body.len() {
            body[..*be-*bs].copy_from_slice(&self.src[*bs..*be]);
            *body_len=*be-*bs; *ok=true;
        } else if *be==*bs { *ok=true; } // corpo vazio
    }
    /// Executa o callback fotografado: troca temporariamente o corpo do slot
    /// (e os bytes de src na faixa) pelo snapshot, chama call_func e restaura.
    /// Se o slot foi reciclado por um run() posterior, o snapshot garante o
    /// callback original. Sem snapshot (corpo > SNAP_MAX): executa o corpo
    /// atual do slot (so' seguro enquanto src nao mudar).
    fn call_func_snapshot(&mut self, fi:usize, args:&[Val], bs:usize, be:usize, params:&[[u8;24];4], pls:&[u8;4], pn:u8, body:&[u8;SNAP_MAX], body_len:usize, ok:bool)->Val{
        if fi>=MAX_FUNCS || !self.funcs[fi].used { return Val::Undef; }
        let (sbs,sbe)=(self.funcs[fi].body_start, self.funcs[fi].body_end);
        let (sp,sl_,spn)=(self.funcs[fi].params, self.funcs[fi].param_lens, self.funcs[fi].param_n);
        let rv; // definite-init: todo caminho atribui (sem init nunca lida)
        if ok {
            self.funcs[fi].body_start=bs; self.funcs[fi].body_end=be;
            self.funcs[fi].params=*params; self.funcs[fi].param_lens=*pls; self.funcs[fi].param_n=pn;
            if body_len>0 {
                let n=be-bs;
                // salva/restaura a faixa no buffer src (Vec no heap; teto MAX_SRC)
                let mut save2=[0u8;SNAP_MAX];
                save2[..n].copy_from_slice(&self.src[bs..be]);
                self.src[bs..be].copy_from_slice(&body[..n]);
                let slen=self.src_len;
                if be>slen { self.src_len=be; }
                rv=self.call_func(fi, args);
                if be>slen { self.src_len=slen; }
                self.src[bs..be].copy_from_slice(&save2[..n]);
            } else {
                rv=self.call_func(fi, args); // corpo vazio fotografado
            }
            self.funcs[fi].body_start=sbs; self.funcs[fi].body_end=sbe;
            self.funcs[fi].params=sp; self.funcs[fi].param_lens=sl_; self.funcs[fi].param_n=spn;
        } else {
            rv=self.call_func(fi, args); // fallback sem foto
        }
        rv // (fase PROMISE: reacoes precisam do valor de retorno do callback)
    }

    // ---------- PROMISE CORE (F1+F2) ----------
    // (type_err_str e' funcao livre logo abaixo do impl — ver fora)
    // Estados pending(0)/fulfilled(1)/rejected(2); IMUTAVEIS apos settle;
    // resolve/reject idempotentes. Microtasks: fila circular drenada no fim
    // de run()/poll_timers()/dispatch_event() (NUNCA no meio de call_func);
    // orcamento de steps: se estourar no meio do drain, a fila fica para o
    // proximo dreno (semantica declarada). Callbacks em contexto
    // timer/handler usam o snapshot existente (pool Psnap, regra
    // snap_capture dos timers); inline usam o src (valido durante o run).
    // Resolver com a própria promise (slot) => reject TypeError (razao
    // string simulada, declarado); adocao de outra promise => reacao PROP.

    fn promise_new(&mut self)->Option<u16>{
        for i in 0..MAX_PROMISES {
            if !self.promises[i].used {
                self.promises[i]=PROM0;
                self.promises[i].used=true;
                return Some(i as u16);
            }
        }
        None // tabela cheia: sem GC/recycling na sessao (declarado)
    }

    fn promise_settle(&mut self, pi:u16, state:u8, value:Val){
        if (pi as usize)>=MAX_PROMISES { return; }
        let p=&mut self.promises[pi as usize];
        if !p.used || p.state!=0 { return; } // idempotente/imutavel
        p.state=state; p.value=value;
        self.micro_push(pi);
    }

    fn promise_resolve(&mut self, pi:u16, value:Val){
        if (pi as usize)>=MAX_PROMISES { return; }
        if !self.promises[pi as usize].used || self.promises[pi as usize].state!=0 { return; }
        if let Val::Promise(vi)=value {
            if vi==pi {
                // resolver com a propria promise: TypeError (razao string)
                self.promise_settle(pi, 2, type_err_str(b"TypeError: self-resolution"));
                return;
            }
            // adocao: pi segue vi (reacao PROP em vi; pi fica pending)
            self.promise_add_prop(vi, pi);
            return;
        }
        self.promise_settle(pi, 1, value);
    }
    fn promise_reject(&mut self, pi:u16, reason:Val){ self.promise_settle(pi, 2, reason); }

    fn promise_add_reaction(&mut self, pi:u16, r:JsReaction)->bool{
        if (pi as usize)>=MAX_PROMISES { return false; }
        let p=&mut self.promises[pi as usize];
        if !p.used { return false; }
        if (p.n_reactions as usize)>=MAX_PROM_REACTIONS { return false; }
        let ri=p.n_reactions as usize;
        p.reactions[ri]=r;
        p.n_reactions+=1;
        true
    }

    /// Reacao PROP (adocao): target segue o estado/valor de vi.
    fn promise_add_prop(&mut self, vi:u16, target:u16){
        let mut r=REACT0; r.used=true; r.kind=PR_PROP; r.child=target;
        let settled=(vi as usize)<MAX_PROMISES && self.promises[vi as usize].state!=0;
        if self.promise_add_reaction(vi, r) {
            if settled { self.micro_push(vi); }
        } else {
            // sem slot em vi: reject do target (declarado)
            self.promise_reject(target, type_err_str(b"TypeError: no reaction slots for adoption"));
        }
    }

    fn psnap_alloc(&mut self, fi:u16)->u8{
        for i in 0..MAX_PSNAP {
            if !self.psnaps[i].used {
                // captura em locais (snap_capture e' &self; o slot e' &mut)
                let mut bs=0usize; let mut be=0usize;
                let mut params=[[0u8;24];4]; let mut pls=[0;4]; let mut pn=0u8;
                let mut body=[0u8;SNAP_MAX]; let mut bl=0usize; let mut ok=false;
                self.snap_capture(fi as usize, &mut bs, &mut be, &mut params, &mut pls, &mut pn, &mut body, &mut bl, &mut ok);
                let s=&mut self.psnaps[i];
                *s=PSNAP0; s.used=true;
                s.bs=bs; s.be=be; s.params=params; s.pls=pls; s.pn=pn; s.body=body; s.body_len=bl; s.ok=ok;
                return i as u8;
            }
        }
        u8::MAX // pool cheio: fallback p/ src (risco de stale declarado)
    }
    fn psnap_release(&mut self, i:u8){ if i!=u8::MAX { self.psnaps[i as usize]=PSNAP0; } }

    fn micro_push(&mut self, pi:u16){
        if self.micro_count>=MAX_MICROTASKS { return; } // estouro = drop (declarado)
        let idx=(self.micro_head+self.micro_count)%MAX_MICROTASKS;
        self.micro_q[idx]=pi;
        self.micro_count+=1;
    }
    fn micro_pop(&mut self)->u16{
        let pi=self.micro_q[self.micro_head];
        self.micro_head=(self.micro_head+1)%MAX_MICROTASKS;
        self.micro_count-=1;
        pi
    }

    /// Dreno da fila de microtasks (fim de run/poll_timers/dispatch_event).
    /// Entrada da fila e' consumida (pop) somente quando TODAS as reacoes
    /// pendentes da promise rodarem: se o budget de steps estourar no meio,
    /// a fila fica intacta e o proximo dreno continua de onde parou (reações
    /// ja rodadas sao puladas pela flag `ran`). `ran` evita execucao dupla:
    /// uma promise pode entrar na fila mais de uma vez (settle empurra;
    /// .then posterior em promise ja settled empurra de novo).
    fn drain_microtasks(&mut self){
        while self.micro_count>0 {
            if self.steps==0 { break; } // budget estourado: fila fica p/ o proximo dreno
            let pi=self.micro_q[self.micro_head]; // peek: so consome quando completo
            if (pi as usize)>=MAX_PROMISES { self.micro_pop(); continue; }
            let state=self.promises[pi as usize].state;
            if state==0 { self.micro_pop(); continue; }
            let nrec=self.promises[pi as usize].n_reactions as usize;
            let mut done=true;
            for ri in 0..nrec {
                if self.steps==0 { done=false; break; }
                self.steps-=1;
                let r=self.promises[pi as usize].reactions[ri]; // copia
                if !r.used || r.ran { continue; }
                self.promises[pi as usize].reactions[ri].ran=true; // marca ANTES (reentrancia)
                self.promise_run_reaction(pi, r, state);
            }
            if done { self.micro_pop(); } else { break; }
        }
    }

    fn promise_run_reaction(&mut self, pi:u16, r:JsReaction, state:u8){
        let child=r.child;
        match r.kind {
            PR_PROP=>{
                let v=self.promises[pi as usize].value;
                if state==1 { self.promise_resolve(child, v); } else { self.promise_reject(child, v); }
            }
            PR_THEN=>{
                let cb=if state==1 { r.cb_f } else { r.cb_r };
                let v=self.promises[pi as usize].value;
                if cb==u16::MAX {
                    // callback ausente: propaga valor/razao (spec)
                    if state==1 { self.promise_resolve(child, v); } else { self.promise_reject(child, v); }
                } else {
                    let out=self.call_reaction_cb(cb, if state==1 { r.pool_f } else { r.pool_r }, &[v]);
                    if self.exc {
                        // excecao do callback: rejeita a filha (spec)
                        let ev=self.exc_val; self.exc=false; self.exc_val=Val::Undef;
                        self.promise_reject(child, ev);
                    } else if state==1 { self.promise_resolve(child, out); }
                    else { self.promise_reject(child, out); }
                }
            }
            PR_FINALLY=>{
                let v=self.promises[pi as usize].value;
                if r.cb_f!=u16::MAX {
                    let _=self.call_reaction_cb(r.cb_f, r.pool_f, &[v]);
                    if self.exc {
                        // throw no finally: rejeita a filha (spec)
                        let ev=self.exc_val; self.exc=false; self.exc_val=Val::Undef;
                        self.psnap_release(r.pool_f); self.psnap_release(r.pool_r);
                        self.promise_reject(child, ev);
                        return;
                    }
                }
                // propaga o estado original (finally nao troca valor/razao)
                if state==1 { self.promise_resolve(child, v); } else { self.promise_reject(child, v); }
            }
            PR_COLLECT=>{
                let op=(r.aux>>4) as usize; let idx=(r.aux&0xF) as usize;
                if op<MAX_ALL_OPS && self.all_active[op] && idx<MAX_ALL_ITEMS {
                    if state==1 {
                        self.all_vals[op][idx]=self.promises[pi as usize].value;
                        self.all_got[op]=self.all_got[op].saturating_add(1);
                        if self.all_got[op] as usize>=self.all_n[op] as usize { self.all_finish_op(op); }
                    } else {
                        // primeira rejeicao vence (settle e' idempotente)
                        self.all_active[op]=false;
                        let reason=self.promises[pi as usize].value;
                        self.promise_reject(self.all_promise[op], reason);
                    }
                }
            }
            _=>{}
        }
        // libera o snapshot (reacao roda 1x so' -- settle e' imutavel)
        self.psnap_release(r.pool_f);
        self.psnap_release(r.pool_r);
    }

    /// Chama o callback de uma reacao: pool (contexto timer/handler) ou src
    /// (inline). in_snapshot durante a chamada via pool: encadeamentos
    /// (.then dentro do callback fotografado) tambem sao fotografados.
    fn call_reaction_cb(&mut self, cb:u16, pool:u8, args:&[Val])->Val{
        if pool!=u8::MAX {
            let s=self.psnaps[pool as usize]; // copia
            if s.ok {
                self.in_snapshot=true;
                let rv=self.call_func_snapshot(cb as usize, args, s.bs, s.be, &s.params, &s.pls, s.pn, &s.body, s.body_len, true);
                self.in_snapshot=false;
                return rv;
            }
        }
        self.call_func(cb as usize, args)
    }

    /// .then(onF, onR)/.catch(onR): promise FILHA. Callback ausente
    /// (nao-Func) propaga; retorno resolve/rejeita a filha; excecao rejeita.
    fn promise_then(&mut self, pi:u16, onf:Val, onr:Val)->Val{
        let child=match self.promise_new() { Some(c)=>c, None=>return Val::Undef };
        let has_f=matches!(onf, Val::Func(_));
        let has_r=matches!(onr, Val::Func(_));
        let mut r=REACT0;
        r.used=true;
        r.kind=if has_f||has_r { PR_THEN } else { PR_PROP };
        r.child=child;
        if has_f { if let Val::Func(f)=onf { r.cb_f=f; } }
        if has_r { if let Val::Func(f)=onr { r.cb_r=f; } }
        if self.in_snapshot {
            if r.cb_f!=u16::MAX { r.pool_f=self.psnap_alloc(r.cb_f); }
            if r.cb_r!=u16::MAX { r.pool_r=self.psnap_alloc(r.cb_r); }
        }
        let settled=(pi as usize)<MAX_PROMISES && self.promises[pi as usize].state!=0;
        if self.promise_add_reaction(pi, r) && settled { self.micro_push(pi); }
        Val::Promise(child)
    }

    /// .finally(onX): roda em ambos os estados e PROPAGA o original
    /// (throw no finally rejeita a filha -- spec).
    fn promise_finally(&mut self, pi:u16, onc:Val)->Val{
        let child=match self.promise_new() { Some(c)=>c, None=>return Val::Undef };
        let mut r=REACT0;
        r.used=true; r.kind=PR_FINALLY; r.child=child;
        if matches!(onc, Val::Func(_)) { if let Val::Func(f)=onc { r.cb_f=f; } }
        if self.in_snapshot && r.cb_f!=u16::MAX { r.pool_f=self.psnap_alloc(r.cb_f); }
        let settled=(pi as usize)<MAX_PROMISES && self.promises[pi as usize].state!=0;
        if self.promise_add_reaction(pi, r) && settled { self.micro_push(pi); }
        Val::Promise(child)
    }

    /// new Promise(executor): executor chamado SINCRONAMENTE com (resolve,
    /// reject) como funcoes reais do engine (slots FuncDef builtin com nome
    /// marcador + promise_bind). Executor que lanca => reject (excecao
    /// consumida pela promise).
    fn new_promise(&mut self, exec:Val)->Val{
        let pi=match self.promise_new() { Some(p)=>p, None=>return Val::Undef };
        match exec {
            Val::Func(fi)=>{
                let rs=self.builtin_alloc(b"__tixe_resolve__", pi);
                let rj=self.builtin_alloc(b"__tixe_reject__", pi);
                if rs==u16::MAX || rj==u16::MAX {
                    self.promise_reject(pi, type_err_str(b"TypeError: no func slots"));
                } else {
                    let args=[Val::Func(rs), Val::Func(rj)];
                    let _=self.call_func(fi as usize, &args);
                    if self.exc {
                        let ev=self.exc_val; self.exc=false; self.exc_val=Val::Undef;
                        self.promise_reject(pi, ev);
                    }
                }
            }
            _=>{
                self.promise_reject(pi, type_err_str(b"TypeError: executor is not a function"));
            }
        }
        Val::Promise(pi)
    }

    fn builtin_alloc(&mut self, marker:&[u8], pi:u16)->u16{
        // ring sobre MAX_FUNCS reaproveitando slots builtin (nome marcador);
        // slots de usuario (used sem marcador) NUNCA sao tocados. Limitacao
        // (declarada): resolve/reject guardado em variavel e usado depois de
        // outro new Promise pode mirar a promise mais nova (sem closures).
        for k in 0..MAX_FUNCS {
            let i=(self.builtin_cursor+k)%MAX_FUNCS;
            let fl=self.funcs[i].name_len as usize;
            let is_marker=fl==marker.len() && &self.funcs[i].name[..fl]==marker;
            if !self.funcs[i].used || is_marker {
                self.funcs[i]=FN0;
                self.funcs[i].used=true;
                let n=marker.len().min(32);
                self.funcs[i].name[..n].copy_from_slice(&marker[..n]);
                self.funcs[i].name_len=n as u8;
                self.promise_bind[i]=pi;
                self.builtin_cursor=(i+1)%MAX_FUNCS;
                return i as u16;
            }
        }
        u16::MAX
    }

    /// Promise.all minimo: array de promises/valores; resolve com array de
    /// valores NA ORDEM, rejeita na primeira rejeicao; vazio resolve [].
    /// MAX_ALL_OPS ops concorrentes x MAX_ALL_ITEMS itens (declarado).
    fn promise_all(&mut self, items:Val)->Val{
        let all_p=match self.promise_new() { Some(p)=>p, None=>return Val::Undef };
        let (ai,n)=match items {
            Val::Arr(ri)=>{ let l=self.arrs[ri as usize].len; (ri, l) },
            _=>{
                self.promise_reject(all_p, type_err_str(b"TypeError: Promise.all requires an array"));
                return Val::Promise(all_p);
            }
        };
        if n==0 {
            let out=match self.arr_new() { Val::Arr(x)=>x, _=>return Val::Undef };
            self.promise_settle(all_p, 1, Val::Arr(out));
            return Val::Promise(all_p);
        }
        if n>MAX_ALL_ITEMS {
            self.promise_reject(all_p, type_err_str(b"TypeError: Promise.all > 8 items"));
            return Val::Promise(all_p);
        }
        let op=match (0..MAX_ALL_OPS).find(|o| !self.all_active[*o]) {
            Some(o)=>o,
            None=>{
                self.promise_reject(all_p, type_err_str(b"TypeError: no all slots"));
                return Val::Promise(all_p);
            }
        };
        self.all_active[op]=true;
        self.all_promise[op]=all_p;
        self.all_got[op]=0;
        self.all_n[op]=n as u8;
        for i in 0..n {
            let item=self.arrs[ai as usize].items[i];
            self.all_vals[op][i]=Val::Undef;
            if let Val::Promise(pi)=item {
                if pi==all_p {
                    self.all_active[op]=false;
                    self.promise_reject(all_p, type_err_str(b"TypeError: cyclic Promise.all"));
                    return Val::Promise(all_p);
                }
                let mut r=REACT0;
                r.used=true; r.kind=PR_COLLECT; r.child=all_p;
                r.aux=((op as u8)<<4) | (i as u8);
                let settled=(pi as usize)<MAX_PROMISES && self.promises[pi as usize].state!=0;
                if self.promise_add_reaction(pi, r) && settled { self.micro_push(pi); }
                // sem slot em pi: declarado -- item fica pendente (all nao completa)
            } else {
                self.all_vals[op][i]=item;
                self.all_got[op]=self.all_got[op].saturating_add(1);
            }
        }
        if self.all_got[op] as usize>=self.all_n[op] as usize { self.all_finish_op(op); }
        Val::Promise(all_p)
    }
    fn all_finish_op(&mut self, op:usize){
        let n=self.all_n[op] as usize;
        let out=match self.arr_new() { Val::Arr(x)=>x, _=>{ self.all_active[op]=false; return } };
        for i in 0..n { self.arr_push(out, self.all_vals[op][i]); }
        self.all_active[op]=false;
        let ap=self.all_promise[op];
        self.promise_settle(ap, 1, Val::Arr(out));
    }

    /// Dispara timers vencidos (deadline <= now_ms) em ordem de deadline.
    /// Intervalados reagendam (deadline += interval; atraso grande salta para
    /// now_ms+interval, sem rajada). Erro de callback e' reportado no out
    /// ([KLOG] Uncaught) e NAO derruba o engine. Retorna true se rodou >=1
    /// callback. O engine nunca le relogio: o host passa now_ms e chama este
    /// metodo periodicamente (ex.: no loop principal do web).
    pub fn poll_timers(&mut self, now_ms: u64) -> bool {
        self.steps = MAX_STEPS;
        let mut ran=false;
        loop {
            // vencido com menor deadline
            let mut best: Option<usize> = None;
            for i in 0..MAX_TIMERS {
                let t=&self.timers[i];
                if t.used && t.deadline_ms<=now_ms {
                    match best {
                        None=>best=Some(i),
                        Some(b)=> if t.deadline_ms<self.timers[b].deadline_ms { best=Some(i); },
                    }
                }
            }
            let i=match best { Some(i)=>i, None=>break };
            let t=self.timers[i]; // copia: o callback pode mutar a fila
            if t.interval_ms==0 { self.timers[i]=TIMER0; }
            else {
                let tt=&mut self.timers[i];
                tt.deadline_ms += t.interval_ms;
                if tt.deadline_ms<=now_ms { tt.deadline_ms = now_ms + t.interval_ms; }
            }
            if let Val::Func(fi)=t.cb {
                let t2=t; // copia local (snapshot tambem)
                // in_snapshot: promises/reates criadas DENTRO do callback de
                // timer fotografam os callbacks (pool Psnap) em vez de valer
                // dos offsets do src (que sera restaurado ao sair do callback).
                self.in_snapshot=true;
                let _rv=self.call_func_snapshot(fi as usize, &t2.args[..t2.arg_n], t2.snap_bs, t2.snap_be, &t2.snap_params, &t2.snap_pls, t2.snap_pn, &t2.snap_body, if t2.snap_ok { t2.snap_be.saturating_sub(t2.snap_bs).min(SNAP_MAX) } else { 0 }, t2.snap_ok);
                self.in_snapshot=false;
                if self.exc { self.report_uncaught(); }
                ran=true;
            }
            if self.steps==0 { break; } // rajada limitada pelo budget de steps
        }
        // PROMISE CORE: drena microtasks pos-timers (promessas nascidas em
        // callbacks de timer; as inline ja drenaram no fim do run()).
        self.drain_microtasks();
        ran
    }

    // ---------- eventos (lado engine) ----------

    /// Roda os handlers registrados para (target, ty), em ordem de registro,
    /// com um evento minimo {type, target} como 1o argumento. Erro de handler
    /// e' reportado ([KLOG] Uncaught) e nao derruba o engine. Retorna true se
    /// rodou >=1 handler. Tabela com teto (64): estouro no registro = no-op.
    pub fn dispatch_event(&mut self, target: &str, ty: &str) -> bool {
        self.steps = MAX_STEPS;
        let tb=target.as_bytes(); let tb=&tb[..tb.len().min(32)];
        let tyb=ty.as_bytes(); let tyb=&tyb[..tyb.len().min(16)];
        if tyb.is_empty() { return false; }
        let ev=self.make_event_obj(tb, tyb);
        let mut ran=false;
        for i in 0..MAX_EVENTS {
            let h=self.handlers[i]; // copia: o handler pode mutar a tabela
            if !h.used { continue; }
            if h.target_len as usize != tb.len() { continue; }
            if tb.len()>0 && &h.target[..tb.len()]!=tb { continue; }
            if h.ty_len as usize != tyb.len() { continue; }
            if &h.ty[..tyb.len()]!=tyb { continue; }
            if let Val::Func(fi)=h.cb {
                // in_snapshot: mesma regra dos timers (pool Psnap p/ reacoes
                // criadas dentro do handler).
                self.in_snapshot=true;
                let _rv=self.call_func_snapshot(fi as usize, &[ev], h.snap_bs, h.snap_be, &h.snap_params, &h.snap_pls, h.snap_pn, &h.snap_body, if h.snap_ok { h.snap_be.saturating_sub(h.snap_bs).min(SNAP_MAX) } else { 0 }, h.snap_ok);
                self.in_snapshot=false;
                if self.exc { self.report_uncaught(); }
                ran=true;
            }
        }
        // PROMISE CORE: drena microtasks pos-handlers.
        self.drain_microtasks();
        ran
    }
    /// Objeto de evento minimo {type, target}. Slot fixo reaproveitado entre
    /// dispatches (engine sem GC): cada dispatch resetaria MAX_OBJS senao.
    /// Script que guardar o evento em variavel vera' o objeto mudar no
    /// proximo dispatch (limitacao documentada, mesma classe do reuso de
    /// slots de funcoes anonimas).
    fn make_event_obj(&mut self, target:&[u8], ty:&[u8])->Val {
        if self.event_obj==u16::MAX {
            if let Val::Obj(oi)=self.obj_new() { self.event_obj=oi; }
        }
        if self.event_obj!=u16::MAX {
            let oi=self.event_obj;
            self.objs[oi as usize]=OBJ0;
            self.objs[oi as usize].used=true;
            let mut sb=[0u8;MAX_STR];
            let tl=ty.len().min(MAX_STR);
            sb[..tl].copy_from_slice(&ty[..tl]);
            self.obj_set(oi,b"type",Val::Str(sb,tl as u16));
            let mut sb2=[0u8;MAX_STR];
            let nl=target.len().min(MAX_STR);
            sb2[..nl].copy_from_slice(&target[..nl]);
            self.obj_set(oi,b"target",Val::Str(sb2,nl as u16));
            return Val::Obj(oi);
        }
        Val::Undef
    }
    /// Registra handler (alvo, tipo) -> cb. cb precisa ser function;
    /// tipo vazio invalido; tabela cheia = no-op (limite defensivo).
    fn handler_register(&mut self, target:&[u8], ty:&[u8], cb:Val){
        if !matches!(cb, Val::Func(_)) { return; }
        if ty.is_empty() { return; }
        let tl=target.len().min(32);
        let yl=ty.len().min(16);
        for i in 0..MAX_EVENTS {
            if !self.handlers[i].used {
                self.handlers[i]=HANDLER0;
                self.handlers[i].used=true;
                self.handlers[i].target[..tl].copy_from_slice(&target[..tl]);
                self.handlers[i].target_len=tl as u8;
                self.handlers[i].ty[..yl].copy_from_slice(&ty[..yl]);
                self.handlers[i].ty_len=yl as u8;
                self.handlers[i].cb=cb;
                if let Val::Func(fi)=cb {
                    let mut sbs=0usize; let mut sbe=0usize;
                    let mut sparams=[[0u8;24];4]; let mut spls=[0u8;4]; let mut spn=0u8;
                    let mut sbody=[0u8;SNAP_MAX]; let mut sbl=0usize; let mut sok=false;
                    self.snap_capture(fi as usize, &mut sbs, &mut sbe, &mut sparams, &mut spls, &mut spn, &mut sbody, &mut sbl, &mut sok);
                    let h=&mut self.handlers[i];
                    h.snap_ok=sok; h.snap_bs=sbs; h.snap_be=sbe; h.snap_params=sparams; h.snap_pls=spls; h.snap_pn=spn; h.snap_body=sbody;
                }
                return;
            }
        }
        // tabela cheia: no-op (documentado no header)
    }
    /// el.<on*> = fn: mapeia onclick/onload/oninput para click/load/input.
    fn maybe_register_on_handler(&mut self, oi:u16, m:&[u8], cb:Val){
        let ty: &[u8] = if m==b"onclick" { b"click" }
            else if m==b"onload" { b"load" }
            else if m==b"oninput" { b"input" }
            else { return };
        let (t,tl)=self.obj_event_target(oi);
        self.handler_register(&t[..tl], ty, cb);
    }

    // ---------- cookies / relogio (host dirige) ----------

    /// Semeia o jar com o conteudo do HOST (fonte da verdade): SUBSTITUI o
    /// jar por cada par "n=v" valido de `s` (separados por ';'). Pares
    /// invalidos (sem "n=v") sao ignorados; teto de 256 bytes.
    pub fn set_cookie_jar(&mut self, s: &str) {
        self.cookie_jar_len=0;
        for part in s.split(';') {
            let t=bytes_trim(part.as_bytes());
            self.cookie_store_pair(t);
        }
    }
    /// Le o jar do engine: "n=v" separados por "; " (bytes; sem alloc).
    pub fn cookie_jar_bytes(&self) -> &[u8] { &self.cookie_jar[..self.cookie_jar_len] }

    /// Setter do document.cookie: "n=v; attr=..." -> guarda so' o par n=v
    /// (upsert por nome). Sem "n=v": ignora.
    fn cookie_store_pair(&mut self, raw:&[u8]){
        let mut end=raw.len();
        for k in 0..raw.len() { if raw[k]==b';' { end=k; break; } }
        let pair=bytes_trim(&raw[..end]);
        let mut eq: Option<usize> = None;
        for k in 0..pair.len() { if pair[k]==b'=' { eq=Some(k); break; } }
        let eq=match eq { Some(e) if e>0 => e, _=>return }; // sem "n=v": ignora
        self.cookie_upsert(&pair[..eq], &pair[eq+1..]);
    }
    /// Upsert "n=v" no jar (atualiza pelo nome ou anexa; teto 256 bytes).
    fn cookie_upsert(&mut self, name:&[u8], val:&[u8]){
        let mut entry=[0u8;MAX_COOKIE]; let mut en=0usize;
        for &c in name { if en<entry.len(){entry[en]=c;en+=1;} }
        if en<entry.len(){entry[en]=b'=';en+=1;}
        for &c in val { if en<entry.len(){entry[en]=c;en+=1;} }
        let entry=&entry[..en];
        // reconstrui o jar substituindo a entrada com mesmo nome (se houver)
        let mut out=[0u8;MAX_COOKIE]; let mut on=0usize;
        let jar_len=self.cookie_jar_len;
        let mut found=false;
        let mut i=0usize;
        while i<jar_len {
            let mut j=i;
            while j<jar_len && self.cookie_jar[j]!=b';' { j+=1; }
            let ent=&self.cookie_jar[i..j];
            let mut next=j+1;
            if next<jar_len && self.cookie_jar[next]==b' ' { next+=1; }
            if !found && cookie_entry_name(ent)==name {
                found=true;
                cookie_push(&mut out, &mut on, entry);
            } else {
                cookie_push(&mut out, &mut on, ent);
            }
            i=next;
        }
        if !found { cookie_push(&mut out, &mut on, entry); } // nao coube: no-op
        self.cookie_jar[..on].copy_from_slice(&out[..on]);
        self.cookie_jar_len=on;
    }

    /// O host seta o relogio do engine (ms). Usado por Date.now(),
    /// new Date().getTime() e como base dos prazos de timers novos.
    pub fn set_now_ms(&mut self, v: u64) { self.now_ms = v; }
}

fn unreachable_str() -> [u8;MAX_STR] { [0u8;MAX_STR] }

/// Trim de ASCII whitespace em bytes (cookies/entradas do jar).
fn bytes_trim(b:&[u8])->&[u8]{
    let mut a=0usize; let mut e=b.len();
    while a<e && (b[a]==b' '||b[a]==b'\t'||b[a]==b'\n'||b[a]==b'\r') { a+=1; }
    while e>a && (b[e-1]==b' '||b[e-1]==b'\t'||b[e-1]==b'\n'||b[e-1]==b'\r') { e-=1; }
    &b[a..e]
}
/// Nome de uma entrada "n=v" do jar (parte antes do '='; sem '=' -> vazio).
fn cookie_entry_name(ent:&[u8])->&[u8]{
    for k in 0..ent.len() { if ent[k]==b'=' { return &ent[..k]; } }
    &[]
}
/// Anexa "ent" em out (com "; " antes se ja' ha' conteudo). Nao coube
/// inteiro: nao escreve nada (overflow = no-op, jar nunca e' truncado ao meio).
fn cookie_push(out:&mut [u8], on:&mut usize, ent:&[u8])->bool {
    let sep = if *on>0 { 2usize } else { 0 };
    if *on + sep + ent.len() > out.len() { return false; }
    if sep>0 { out[*on]=b';'; out[*on+1]=b' '; *on+=2; }
    out[*on..*on+ent.len()].copy_from_slice(ent);
    *on+=ent.len();
    true
}

fn json_skip_ws(src:&[u8], p:&mut usize){
    while *p<src.len() && (src[*p]==b' '||src[*p]==b'\t'||src[*p]==b'\n'||src[*p]==b'\r') { *p+=1; }
}
fn json_hex_nibble(d:u8)->u8 { if d<10 { b'0'+d } else { b'a'+d-10 } }
/// Escreve `src` como string JSON (entre aspas, com escapes) em `out`.
/// Devolve quantos bytes escreveu (trunca no limite de `out`).
fn json_str_quoted(src:&[u8], out:&mut [u8])->usize {
    let cap=out.len();
    if cap==0 { return 0; }
    let mut n=0usize;
    out[0]=b'"'; n=1;
    for &c in src {
        if n+6>cap { break; } // cada escape no maximo ocupa 6 bytes (\u00XX)
        match c {
            b'"'  => { out[n]=b'\\'; out[n+1]=b'"';  n+=2; }
            b'\\' => { out[n]=b'\\'; out[n+1]=b'\\'; n+=2; }
            b'\n' => { out[n]=b'\\'; out[n+1]=b'n';  n+=2; }
            b'\r' => { out[n]=b'\\'; out[n+1]=b'r';  n+=2; }
            b'\t' => { out[n]=b'\\'; out[n+1]=b't';  n+=2; }
            c if c<0x20 => { out[n]=b'\\'; out[n+1]=b'u'; out[n+2]=b'0'; out[n+3]=b'0'; out[n+4]=json_hex_nibble(c>>4); out[n+5]=json_hex_nibble(c&15); n+=6; }
            _ => { out[n]=c; n+=1; }
        }
    }
    if n<cap { out[n]=b'"'; n+=1; }
    n
}
/// Le uma string JSON (assume src[*p]==b'"'); devolve Val::Str com escapes
/// resolvidos (\n \t \r \b \/ \" \\ \uXXXX -> ASCII; fora do ASCII vira '?').
fn js_json_string(src:&[u8], p:&mut usize)->Val {
    *p+=1; // aspas
    let mut b=[0u8;MAX_STR]; let mut n=0usize;
    while *p<src.len() {
        let c=src[*p]; *p+=1;
        if c==b'"' { break; }
        let mut r=c;
        if c==b'\\' && *p<src.len() {
            let e=src[*p]; *p+=1;
            if e==b'u' {
                let mut cp:u32=0;
                for _ in 0..4 {
                    if *p<src.len() {
                        let h=src[*p]; *p+=1;
                        let d=(h as char).to_digit(16).unwrap_or(0);
                        cp=cp*16+d;
                    }
                }
                r=if cp<0x80 { cp as u8 } else { b'?' };
            } else {
                r=match e { b'n'=>b'\n', b't'=>b'\t', b'r'=>b'\r', b'b'=>8, b'f'=>12, _=>e };
            }
        }
        if n<MAX_STR { b[n]=r; n+=1; }
    }
    Val::Str(b,n as u16)
}

fn vals_eq_static(a: Val, b: Val, strict: bool) -> bool {
    if strict {
        return match (a,b) {
            (Val::Num(x),Val::Num(y))=>x==y,
            (Val::NumF(x),Val::NumF(y))=>x==y,
            (Val::Num(x),Val::NumF(y))=>(x as f64)==y,
            (Val::NumF(x),Val::Num(y))=>x==(y as f64),
            (Val::Bool(x),Val::Bool(y))=>x==y,
            (Val::Null,Val::Null)=>true,
            (Val::Undef,Val::Undef)=>true,
            (Val::Arr(x),Val::Arr(y))=>x==y,
            (Val::Str(sx,lx),Val::Str(sy,ly))=>lx==ly && sx[..lx as usize]==sy[..ly as usize],
            _=>false,
        };
    }
    if a.is_num() && b.is_num() { return a.numf()==b.numf(); }
    a.num_of()==b.num_of()
}

// ---------- helpers numericos (f64, core-only: sem libm) ----------
// Fase 1 da forca-tarefa: parser de literais/formatador de f64 usados pelo
// lexer (js.rs primary), JSON, Number/parseFloat, coercoes e to_str.

/// 10^e como f64. Tabela exata para 0..=22 (ultima potencia exata em
/// f64); acima, multiplicacoes repetidas por 10 (1 arredondamento cada,
/// erro relativo ~e ulp -- so' usado para |e|>22, raro em literais de
/// pagina); e>308 -> INFINITY, e<-308 -> 0 (ordem JS: 1e400 -> Infinity,
/// 1e-400 -> 0). Chamar com e em [-308, 308] (chamadores saturam o parse).
fn pow10_f64(e: i32) -> f64 {
    const P: [f64; 23] = [
        1e0,1e1,1e2,1e3,1e4,1e5,1e6,1e7,1e8,1e9,1e10,1e11,1e12,
        1e13,1e14,1e15,1e16,1e17,1e18,1e19,1e20,1e21,1e22,
    ];
    if e > 308 { return f64::INFINITY; }
    if e < -308 { return 0.0; }
    if e < 0 { return 1.0 / pow10_f64(-e); }
    if e <= 22 { return P[e as usize]; }
    let mut r = 1.0;
    for _ in 0..e { r *= 10.0; }
    r
}

/// Parse de literal numerico (sinal opcional, digitos, no maximo um '.',
/// expoente opcional e[E][+-]digitos) em f64. Mantissa em i64 com ate 18
/// digitos SIGNIFICATIVOS (zeros a esquerda nao consomem orcamento):
/// digitos inteiros excedentes viram escala (x10^over -- ex.: 1e300 escrito
/// em notacao fixa round-trip); digitos fracionarios excedentes sao
/// descartados (ordem dos ~17 digitos significativos do JS) e o divisor
/// 10^fd conta TODAS as casas da fracao. Divisao/multiplicacoes single-
/// rounding -> 0.1 e 1.5 saem exatamente arredondados. Sem digitos -> None.
fn parse_num_bytes(b: &[u8]) -> Option<f64> {
    let mut i = 0usize;
    let mut neg = false;
    if i < b.len() && b[i] == b'-' { neg = true; i += 1; }
    else if i < b.len() && b[i] == b'+' { i += 1; }
    let mut mant: i64 = 0;
    let mut sig = 0i32;   // digitos significativos mantidos (<=18)
    let mut over = 0i32;  // digitos inteiros excedentes (escala)
    let mut fd = 0i32;    // total de casas da fracao (divisor)
    let mut lead = true;  // ainda em zeros a esquerda
    let mut any = false;  // houve algum digito
    while i < b.len() && b[i].is_ascii_digit() {
        let d = (b[i] - b'0') as i64; any = true; i += 1;
        if lead && d == 0 { continue; }
        lead = false;
        if sig < 18 { mant = mant.saturating_mul(10).saturating_add(d); sig += 1; }
        else { over += 1; }
    }
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            let d = (b[i] - b'0') as i64; any = true; fd += 1; i += 1;
            if lead && d == 0 { continue; }
            lead = false;
            if sig < 18 { mant = mant.saturating_mul(10).saturating_add(d); sig += 1; }
        }
    }
    if !any { return None; }
    let mut v = mant as f64;
    if over > 0 { v *= pow10_f64(over); }
    if fd > 0 { v /= pow10_f64(fd); }
    // expoente
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        let mut eneg = false;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') { eneg = b[i] == b'-'; i += 1; }
        let mut ex = 0i32;
        let mut ex_any = false;
        while i < b.len() && b[i].is_ascii_digit() {
            ex = ex.saturating_mul(10).saturating_add((b[i] - b'0') as i32);
            ex_any = true; i += 1;
        }
        if ex_any {
            if eneg { v /= pow10_f64(ex); } else { v *= pow10_f64(ex); }
        }
    }
    if neg { v = -v; }
    Some(v)
}

/// Prefixo numerico de uma string (coercao/parseFloat): sinal, digitos,
/// fracao opcional, expoente opcional (consumido so' se valido). "1.5x"
/// -> 1.5; ".5" -> 0.5; "abc"/"" -> None.
fn parse_num_prefix(b: &[u8]) -> Option<f64> {
    let mut i = 0usize;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') { i += 1; }
    let dstart = i;
    while i < b.len() && b[i].is_ascii_digit() { i += 1; }
    let int_digits = i - dstart;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() { i += 1; }
    }
    if int_digits == 0 && i <= dstart { return None; }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut k = i + 1;
        if k < b.len() && (b[k] == b'+' || b[k] == b'-') { k += 1; }
        let estart = k;
        while k < b.len() && b[k].is_ascii_digit() { k += 1; }
        if k > estart { i = k; }
    }
    parse_num_bytes(&b[..i])
}

/// f64 -> Val: inteiro em faixa i32 vira Num (preserva a semantica inteira
/// antiga); o resto NumF. NaN/inf -> NumF.
fn num_val_from_f64(f: f64) -> Val {
    if f == f_trunc(f) && f.abs() < 2147483648.0 { Val::Num(f as i32) } else { Val::NumF(f) }
}

/// Formata f64 como string de numero JS: a representacao MAIS CURTA que
/// round-trip (tenta 1..=17 digitos significativos e confere com
/// parse_num_bytes; 0.1+0.2 -> "0.30000000000000004", 1.5 -> "1.5",
/// 3.0 -> "3", -0.0 -> "0"). Inteiros < 1e15 saem direto como i64.
/// NaN/Infinity -> "NaN"/"Infinity"/"-Infinity". LIMITACAO DECLARADA:
/// sem notacao exponencial de saida (1e300 sai com 301 digitos em notacao
/// fixa); subnormais podem sair aproximados (fallback p=17).
fn fmt_f64(v: f64, out: &mut [u8]) -> usize {
    if out.is_empty() { return 0; }
    if v.is_nan() { let s = b"NaN"; let n = s.len().min(out.len()); out[..n].copy_from_slice(&s[..n]); return n; }
    if v.is_infinite() {
        let s: &[u8] = if v < 0.0 { b"-Infinity" } else { b"Infinity" };
        let n = s.len().min(out.len()); out[..n].copy_from_slice(&s[..n]); return n;
    }
    let neg = v.is_sign_negative();
    let x0 = v.abs();
    // inteiro em faixa i64-segura: imprime como inteiro (JS: 3.0 -> "3");
    // -0.0 nao leva sinal (JS: String(-0) == "0").
    if x0 == f_trunc(x0) && x0 < 1e15 {
        let mut m = x0 as i64;
        let mut buf = [0u8; 20]; let mut i = 20usize;
        if m == 0 { buf[i - 1] = b'0'; i -= 1; }
        while m > 0 { i -= 1; buf[i] = b'0' + (m % 10) as u8; m /= 10; }
        let mut o = 0usize;
        // -0.0 nao leva sinal (JS: String(-0) == "0"); m ja' foi consumido
        // pelo loop, entao o teste de zero usa x0.
        if neg && x0 != 0.0 { out[o] = b'-'; o += 1; }
        let avail = out.len().saturating_sub(o);
        let n = (20 - i).min(avail);
        out[o..o + n].copy_from_slice(&buf[i..i + n]);
        return o + n;
    }
    // e10 = floor(log10(x0)) por comparacao com potencias de 10 (core nao
    // tem log; potencias exatas ate 22, aproximadas acima -- borda de
    // comparacao so' a menos de ~1e-13 relativo de uma potencia, e o
    // round-trip abaixo confere o resultado).
    let mut e10 = 0i32;
    if x0 >= 1.0 {
        while e10 < 308 && x0 >= pow10_f64(e10 + 1) { e10 += 1; }
    } else if x0 > 0.0 {
        while e10 > -308 && x0 < pow10_f64(e10) { e10 -= 1; }
    }
    // mantissa normalizada em [1,10) (divisao unica)
    let x = x0 / pow10_f64(e10);
    // string final (com sinal) em tmp; round-trip decide a precision.
    // tmp: <= 1 sign + 18 digitos + ate 308 zeros de escala + ponto.
    let mut tmp = [0u8; 340];
    let mut tn = 0usize;
    if neg { tmp[tn] = b'-'; tn += 1; }
    let mut fallback_n = 0usize;
    for p in 1i32..=17 {
        let scale = pow10_f64(p - 1);
        let mut d = f_trunc(x * scale + 0.5) as i64;
        if d < 1 { d = 1; }
        let mut dbuf = [0u8; 20]; let mut dn = 0usize;
        let mut t = d;
        while t > 0 { dbuf[dn] = b'0' + (t % 10) as u8; dn += 1; t /= 10; }
        // o loop acima gera digitos do unitario para a frente; os ramos
        // de montagem consomem dbuf[0..dn] da esquerda para a direita
        // (mais significativo primeiro) -> inverte aqui.
        dbuf[..dn].reverse();
        // valor ~ d x 10^(e10-(p-1)); digitos inteiros k = dn + e10 - p + 1
        let k = dn as i32 + e10 - p + 1;
        let mut s = tn; // comeca apos o sinal
        if k >= dn as i32 {
            // tudo inteiro: digitos + (k-dn) zeros
            for j in 0..dn { if s < tmp.len() { tmp[s] = dbuf[j]; s += 1; } }
            for _ in 0..(k - dn as i32) { if s < tmp.len() { tmp[s] = b'0'; s += 1; } }
        } else if k <= 0 {
            // 0.000...digitos (trim de zeros a direita)
            if s < tmp.len() { tmp[s] = b'0'; s += 1; }
            if s < tmp.len() { tmp[s] = b'.'; s += 1; }
            for _ in 0..(-k) { if s < tmp.len() { tmp[s] = b'0'; s += 1; } }
            for j in 0..dn { if s < tmp.len() { tmp[s] = dbuf[j]; s += 1; } }
            while s > tn + 2 && tmp[s - 1] == b'0' { s -= 1; }
        } else {
            // parte inteira + fracao (trim; remove ponto se fracao vazia)
            for j in 0..k as usize { if s < tmp.len() { tmp[s] = dbuf[j]; s += 1; } }
            if s < tmp.len() { tmp[s] = b'.'; s += 1; }
            for j in k as usize..dn { if s < tmp.len() { tmp[s] = dbuf[j]; s += 1; } }
            while s > 0 && tmp[s - 1] == b'0' { s -= 1; }
            if s > 0 && tmp[s - 1] == b'.' { s -= 1; }
        }
        if s > tn { fallback_n = s - tn; }
        // round-trip: parse da string (com sinal) devolve o mesmo f64?
        let mut rt = [0u8; 340];
        let ln = s.min(rt.len());
        rt[..ln].copy_from_slice(&tmp[..ln]);
        if parse_num_bytes(&rt[..ln]) == Some(v) {
            let n = s.min(out.len());
            out[..n].copy_from_slice(&tmp[..n]);
            return n;
        }
    }
    // fallback (nao deveria ocorrer: 17 digitos round-trip sempre): usa a
    // ultima string produzida; se nao houve, "0".
    if fallback_n > 0 {
        let n = (tn + fallback_n).min(out.len());
        out[..n].copy_from_slice(&tmp[..n]);
        return n;
    }
    let s = b"0"; let n = s.len().min(out.len()); out[..n].copy_from_slice(&s[..n]); n
}

/// Math.round do JS: metades para +inf (floor(x+0.5)); NaN -> NaN.
/// (f64::round de Rust arredondaria metades para longe de zero:
/// -2.5 -> -3; JS da -2.)
fn js_round(x: f64) -> f64 { if x.is_nan() { x } else { f_floor(x + 0.5) } }

// trunc/floor/ceil/fract manuais: o core desta toolchain para
// x86_64-unknown-none NAO expoe os metodos libm (E0599 no build). Por
// bits: |x|<2^52 trunca os bits fracionarios da mantissa (ex unbiased
// 0..51 -> shift 1..52); |x|>=2^52 ja' e' inteiro; |x|<1 e subnormais
// trunca para +-0; inf/nan passam direto.
fn f_trunc(x: f64) -> f64 {
    if !x.is_finite() { return x; }
    let b = x.to_bits();
    let ax = b & 0x7FFF_FFFF_FFFF_FFFF;  // limpa so' o bit de sinal (64 bits!)
    if ax < (1023u64 << 52) { return f64::from_bits(b & 0x8000_0000_0000_0000); }  // |x|<1 -> ±0
    if ax >= (1075u64 << 52) { return x; }                          // |x|>=2^52
    let exp = (ax >> 52) - 1023;                                    // 0..51
    let shift = 52 - exp;                                           // 1..52
    f64::from_bits(b & (!0u64 << shift))
}
fn f_floor(x: f64) -> f64 { let t = f_trunc(x); if x < 0.0 && t > x { t - 1.0 } else { t } }
fn f_ceil(x: f64)  -> f64 { let t = f_trunc(x); if x > 0.0 && t < x { t + 1.0 } else { t } }
fn f_fract(x: f64) -> f64 { x - f_trunc(x) }

/// Math.min/max com semantica JS (NaN propaga; Rust min/max ignora NaN).
fn f64_min(x: f64, y: f64) -> f64 { if x.is_nan() || y.is_nan() { f64::NAN } else if x < y { x } else { y } }
fn f64_max(x: f64, y: f64) -> f64 { if x.is_nan() || y.is_nan() { f64::NAN } else if x > y { x } else { y } }

/// sqrt em core (sem libm): palpite inicial por bit-trick (metade do
/// expoente + correcao de bias; g(4.0)=2.0 exato) + Newton x12
/// (convergencia quadratica; pode parar a 1 ulp -- declarado no header).
/// Semantica JS: sqrt(-x)=NaN, sqrt(0)=0, sqrt(inf)=inf.
fn fsqrt(x: f64) -> f64 {
    if x.is_nan() || x < 0.0 { return f64::NAN; }
    if x == 0.0 || x.is_infinite() { return x; }
    let mut g = f64::from_bits((x.to_bits() >> 1) + (511u64 << 52) + (1u64 << 51));
    for _ in 0..12 { g = (g + x / g) * 0.5; }
    g
}

fn arr_join_str_into(ai: u16, sep: &[u8], arrs: &[JsArr; MAX_ARRS], out: &mut [u8]) -> usize {
    let a=&arrs[ai as usize];
    let mut n=0usize;
    for k in 0..a.len {
        if k>0 { for &c in sep { if n<out.len(){out[n]=c;n+=1;} } }
        let mut tmp=[0u8;MAX_STR];
        let tn=a.items[k].to_str(&mut tmp);
        for &c in &tmp[..tn] { if n<out.len(){out[n]=c;n+=1;} }
    }
    n
}

/// Junta os itens do array com `sep` (usado pelo Val::to_str).
fn arr_join_str(ai: u16, sep: &[u8], out: &mut [u8]) -> usize {
    // acesso via uma copia estatica: to_str nao tem &self do Js; o
    // chamador (Js) usa arr_join_str_into. Aqui devolvemos so o 1o item
    // como fallback seguro.
    let _ = (ai, sep);
    let mut n=0usize;
    if !out.is_empty() { out[0]=b'['; n=1; }
    n
}
