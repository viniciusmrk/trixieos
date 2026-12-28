// Cursor seta clássica Windows (12x19), branco com contorno preto 1px.
 // Hotspot (0,0) no bico superior-esquerdo.
 // Silhueta preenchida da seta clássica (cabeça triangular + cauda sólida).
pub const CUR_W: i32 = 12;
pub const CUR_H: i32 = 19;

// Cobertura/forma do cursor (255 = pixel do cursor, 0 = transparente).
// Silhueta preenchida da seta clássica: 12 colunas x 19 linhas.
pub static CURSOR_COV: [[u8; 12]; 19] = [
    [255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], // 0  seta head row 0
    [255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0], // 1  seta head row 1
    [255, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0], // 2  seta head row 2
    [255, 255, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0], // 3  seta head row 3
    [255, 255, 255, 255, 255, 255, 0, 0, 0, 0, 0, 0], // 4  seta head row 4
    [255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 0, 0], // 5  seta head row 5
    [255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 0], // 6  seta head row 6
    [255, 255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0], // 7  seta head row 7
    [255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0, 0], // 8  seta head row 8
    [255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0], // 9  seta head row 9
    [255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255], // 10 seta head row 10
    [255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255], // 11 seta tail row 11
    [255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 0], // 12 seta tail row 12
    [255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 0], // 13 seta tail row 13
    [255, 255, 255, 0, 255, 255, 255, 255, 255, 0, 0, 0], // 14 seta tail row 14
    [255, 255, 0, 0, 0, 255, 255, 255, 255, 0, 0, 0], // 15 seta tail row 15
    [0, 0, 0, 0, 0, 255, 255, 255, 255, 255, 0, 0], // 16 seta tail row 16
    [0, 0, 0, 0, 0, 0, 255, 255, 255, 255, 0, 0], // 17 seta tail row 17
    [0, 0, 0, 0, 0, 0, 255, 255, 0, 0, 0, 0], // 18 (vazio)
];