fn main() {
    println!("cargo:rustc-link-search=native=csrc");
    println!("cargo:rustc-link-lib=static=mp3wrap");
    println!("cargo:rerun-if-changed=csrc/mp3wrap.c");
    println!("cargo:rerun-if-changed=csrc/minimp3.h");
    println!("cargo:rerun-if-changed=csrc/libmp3wrap.a");
}
