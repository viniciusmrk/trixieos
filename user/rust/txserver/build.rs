//! Gera o modulo `srvlogic` a partir da fonte canonica da crate
//! trixie-serverlogic (../serverlogic/src/lib.rs), removendo o
//! que e' especifico de crate raiz (#![no_std], import de
//! PanicInfo e o panic_handler — o binario usa o da irongfx).
//! Nunca editar o arquivo gerado: a fonte e' a da crate.
use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let src_path = manifest_dir.join("../serverlogic/src/lib.rs");
    println!("cargo:rerun-if-changed={}", src_path.display());
    let src = std::fs::read_to_string(&src_path).expect("ler serverlogic");
    let mut out = String::new();
    let mut lines = src.lines().peekable();
    // pula ate o fim do bloco do panic_handler
    let mut skipping_panic = false;
    while let Some(line) = lines.next() {
        let t = line.trim();
        if t == "#![no_std]" || t.starts_with("use core::panic::PanicInfo") {
            continue;
        }
        if let Some(rest) = line.strip_prefix("//!") {
            out.push_str("//");
            out.push_str(rest);
            out.push('\n');
            continue;
        }
        if t == "#[panic_handler]" {
            skipping_panic = true;
            continue;
        }
        if skipping_panic {
            if t == "}" && line.starts_with('}') {
                skipping_panic = false;
            }
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR do cargo"));
    std::fs::write(out_dir.join("serverlogic.rs"), out).expect("escrever modulo gerado");
}
