use std::{env, path::PathBuf};
fn main() {
    for input in ["assets/app.res", "assets/app.x64.o"] {
        println!("cargo:rerun-if-changed={input}");
    }
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || env::var("CARGO_CFG_TARGET_ARCH").as_deref() != Ok("x86_64")
    {
        return;
    }
    let asset = if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bin=msix-portatil=/MANIFEST:NO");
        "assets/app.res"
    } else {
        "assets/app.x64.o"
    };
    let path = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join(asset);
    println!("cargo:rustc-link-arg-bin=msix-portatil={}", path.display());
}
