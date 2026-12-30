//! Links libXcursor, from the folder that the development shell names.

fn main() {
    let name = "YUNA_LIBXCURSOR";
    println!("cargo:rerun-if-env-changed={name}");
    println!("cargo:rerun-if-changed=build.rs");
    let folder = std::env::var(name).unwrap_or_else(|_| panic!("`nix develop` sets {name}"));
    println!("cargo:rustc-link-search=native={folder}");
    println!("cargo:rustc-link-lib=dylib=Xcursor");
    println!("cargo:rustc-link-arg=-Wl,-rpath,{folder}");
}
