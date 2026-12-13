fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        cc::Build::new()
            .file("src/unix/x11_native.c")
            .file("src/unix/pen.c")
            .compile("tunakvm_x11");
        println!("cargo:rustc-link-lib=X11");
        println!("cargo:rustc-link-lib=dl");
        println!("cargo:rerun-if-changed=src/unix/x11_native.c");
        println!("cargo:rerun-if-changed=src/unix/pen.c");
    }
}
