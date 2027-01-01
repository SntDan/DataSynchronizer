#[cfg(feature = "desktop")]
fn main() {
    use std::{env, path::PathBuf};
    println!("cargo:rerun-if-env-changed=QT_ROOT");
    println!("cargo:rerun-if-changed=ui");
    println!("cargo:rerun-if-changed=src/bridge.rs");
    let root = std::path::absolute(PathBuf::from(
        env::var_os("QT_ROOT").unwrap_or_else(|| ".qt".into()),
    ))
    .expect("Set QT_ROOT to Qt 6.12.0 MSVC x64 or install it under .qt");
    let include = root.join("include");
    let mut builder = cxx_build::bridge("src/bridge.rs");
    builder
        .std("c++17")
        .flag_if_supported("/EHsc")
        .include(&include)
        .include(".")
        .file("ui/window.cpp")
        .file("ui/model.cpp")
        .flag_if_supported("/utf-8")
        .flag_if_supported("/Zc:__cplusplus")
        .flag_if_supported("/permissive-")
        .define("QT_NO_KEYWORDS", None)
        .define("QT_NO_DEBUG", None)
        .define("NOMINMAX", None);
    if cfg!(feature = "ui-tests") {
        builder.define("DS_UI_TESTS", None);
    }
    for module in ["Widgets", "Gui", "Core"] {
        builder.include(include.join(format!("Qt{module}")));
    }
    builder.compile("ds_ui");
    println!(
        "cargo:rustc-link-search=native={}",
        root.join("lib").display()
    );
    for module in ["Widgets", "Gui", "Core"] {
        println!("cargo:rustc-link-lib=dylib=Qt6{module}");
    }
}
#[cfg(not(feature = "desktop"))]
fn main() {}
