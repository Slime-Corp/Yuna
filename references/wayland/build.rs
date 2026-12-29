//! Links libwayland's server, from the folder that the development shell names.

fn main() {
    println!("cargo:rerun-if-env-changed=YUNA_LIBWAYLAND");
    let folder = std::env::var("YUNA_LIBWAYLAND")
        .expect("YUNA_LIBWAYLAND, which `nix develop` sets, names libwayland's folder");
    println!("cargo:rustc-link-search=native={folder}");
    println!("cargo:rustc-link-lib=dylib=wayland-server");
    println!("cargo:rustc-link-arg=-Wl,-rpath,{folder}");
}
