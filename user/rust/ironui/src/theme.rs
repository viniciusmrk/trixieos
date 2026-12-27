// Paleta unica dos apps (IronUI). Tokens semanticos: apps devem usar
// estas constantes em vez de hexadecimais soltos, para as janelas
// parecerem do mesmo sistema.
pub const BG: u32 = 0x1E1E2E; // fundo de conteudo
pub const SURFACE: u32 = 0x2A2D3A; // paineis elevados
pub const SURFACE2: u32 = 0x232E45; // barras/inputs (Web usa o mesmo)
pub const TEXT: u32 = 0xEAF0FA;
pub const MUTED: u32 = 0x8A94A6;
pub const ACCENT: u32 = 0x4DA3FF;
pub const BORDER: u32 = 0x3A4A66;
pub const DANGER: u32 = 0xE06C75;
pub const OK: u32 = 0x4CAF50;

// tokens de janela/popup (valores historicos do Arquivos, agora
// centralizados: trocar aqui muda o sistema inteiro)
pub const WIN_BG: u32 = 0x1A1E26; // fundo da janela/lista
pub const SIDEBAR_BG: u32 = 0x181B21; // barra lateral
pub const PANEL: u32 = 0x232831; // modal/popover principal
pub const PANEL_DARK: u32 = 0x20242C; // campo/painel interno
pub const TITLEBAR: u32 = 0x2D3440; // barra de titulo de modal
pub const MENU_BG: u32 = 0x2A2F38; // menu de contexto
pub const INPUT_BG: u32 = 0x171B22; // entrada de texto
pub const HOVER: u32 = 0x343B47; // hover de item/botao
pub const TEXT_SOFT: u32 = 0xDCE3EC; // texto secundario claro
pub const TEXT_DIM: u32 = 0xAAB4C2; // texto descrido/esmaecido
pub const SCROLL_THUMB: u32 = 0x4A5565;
pub const WHITE: u32 = 0xFFFFFF;

// ---------- aliases com prefixo COL_ (compatibilidade com apps existentes) ----------
pub const COL_BG: u32 = BG;
pub const COL_PANEL: u32 = PANEL;
pub const COL_TEXT: u32 = TEXT;
pub const COL_TEXT2: u32 = TEXT_SOFT;
pub const COL_DIM: u32 = TEXT_DIM;
pub const COL_ACCENT: u32 = ACCENT;
pub const COL_ACCENT_D: u32 = 0x2B7CD3;
pub const COL_BORDER: u32 = BORDER;
pub const COL_HOVER: u32 = HOVER;
pub const COL_TRACK: u32 = SLIDER_TRACK;
pub const COL_MUTED: u32 = MUTED;
pub const COL_OK: u32 = OK;
pub const COL_DANGER: u32 = DANGER;

// ---------- cores estilo Windows 11 ----------
// Acrilico/Mica (fundo translúcido simulado)
pub const ACRYLIC_BG: u32 = 0x20232B; // fundo acrilico escuro
pub const ACRYLIC_BORDER: u32 = 0x3A4150; // borda acrilica
// Barra de título Win11
pub const TITLEBAR_ACTIVE: u32 = 0x2E3A4A; // ativa
pub const TITLEBAR_INACTIVE: u32 = 0x222833; // inativa
// Botões de janela (padrão Win11: fechar/min/max à ESQUERDA com cores originais)
pub const WINBTN_CLOSE: u32 = 0xC42B1C; // vermelho
pub const WINBTN_CLOSE_HOV: u32 = 0xE84545;
pub const WINBTN_MIN: u32 = 0xF2C14E; // amarelo
pub const WINBTN_MIN_HOV: u32 = 0xF6D56E;
pub const WINBTN_MAX: u32 = 0x4CAF50; // verde
pub const WINBTN_MAX_HOV: u32 = 0x6FBB6F;
// Controles
pub const TOGGLE_ON: u32 = 0x0078D7; // azul Win11 ligado
pub const TOGGLE_OFF: u32 = 0x4A4A4A;
pub const TOGGLE_KNOB: u32 = 0xFFFFFF;
pub const SLIDER_TRACK: u32 = 0x3A3F4A;
pub const SLIDER_FILL: u32 = 0x0078D7;
pub const SLIDER_THUMB: u32 = 0xFFFFFF;
// Lista/seleção
pub const LIST_SELECTED: u32 = 0x0078D7;
pub const LIST_SELECTED_TEXT: u32 = 0xFFFFFF;
pub const LIST_HOVER: u32 = 0x2F333A;
// Scrollbar
pub const SCROLL_TRACK: u32 = 0x1E222A;
pub const SCROLL_THUMB_WIN11: u32 = 0x4A5565;
