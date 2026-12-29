//! Links libwayland's server, from the folder that the development shell names, and what `wayland-scanner` writes of
//! the protocols that Yuna has the code of: a table of its interfaces, and one of its enumerations.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let folder = from_the_shell("YUNA_LIBWAYLAND");
    println!("cargo:rustc-link-search=native={folder}");
    println!("cargo:rustc-link-lib=dylib=wayland-server");
    println!("cargo:rustc-link-arg=-Wl,-rpath,{folder}");

    let include = from_the_shell("YUNA_LIBWAYLAND_INCLUDE");
    let scanner = from_the_shell("YUNA_WAYLAND_SCANNER");
    let core = Path::new(&from_the_shell("YUNA_WAYLAND_XML")).join("wayland.xml");
    let protocols = from_the_shell("YUNA_WAYLAND_PROTOCOLS");
    let xdg_shell = Path::new(&protocols).join("stable/xdg-shell/xdg-shell.xml");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets it"));

    let scan = |what: &str, description: &Path, to: &str| {
        let to = out.join(to);
        run(Command::new(&scanner).arg(what).args([description, &to]));
        std::fs::read_to_string(to).expect("just written")
    };
    let headers = scan("server-header", &core, "wayland.h")
        + &scan("server-header", &xdg_shell, "xdg-shell.h");
    // The client's code alone says which requests end their object.
    let clients = scan("client-header", &core, "wayland-client.h")
        + &scan("client-header", &xdg_shell, "xdg-shell-client.h");
    std::fs::write(out.join("destructors"), destructors(&clients)).expect("room for a file");
    // libwayland holds the core's own.
    scan("private-code", &xdg_shell, "xdg-shell.c");
    std::fs::write(out.join("tables.c"), tables(&headers)).expect("room for a file");

    let mut objects = Vec::new();
    for source in ["xdg-shell", "tables"] {
        let object = out.join(format!("{source}.o"));
        let source = out.join(format!("{source}.c"));
        run(Command::new("cc")
            .args(["-std=c11", "-O1", "-fPIC", "-I", &include, "-c"])
            .arg(source)
            .arg("-o")
            .arg(&object));
        objects.push(object);
    }
    let library = out.join("libyuna_tables.a");
    run(Command::new("ar").arg("crs").arg(library).args(objects));
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=yuna_tables");
    println!("cargo:rerun-if-changed=build.rs");
}

fn from_the_shell(name: &str) -> String {
    println!("cargo:rerun-if-env-changed={name}");
    std::env::var(name).unwrap_or_else(|_| panic!("`nix develop` sets {name}"))
}

fn run(command: &mut Command) {
    let status = command.status();
    assert!(
        status.as_ref().is_ok_and(std::process::ExitStatus::success),
        "{command:?}: {status:?}"
    );
}

/// The requests that end their object, a line each, `WL_SURFACE_DESTROY`: those that a client's function sends with
/// `WL_MARSHAL_FLAG_DESTROY`, on the same line or on the next.
fn destructors(headers: &str) -> String {
    let calls = headers.split("wl_proxy_marshal_flags(").skip(1);
    let ended = calls
        .filter_map(|call| call.split_once(';'))
        .filter(|(call, _)| call.contains("WL_MARSHAL_FLAG_DESTROY"))
        .map(|(call, _)| call.split(',').nth(1).expect("the request's number").trim());
    ended.fold(String::new(), |lines, name| lines + name + "\n")
}

/// C's tables of what the headers declare: each `extern const struct wl_interface NAME_interface;`, and each
/// `NAME_is_valid(uint32_t value, uint32_t version)`.
fn tables(headers: &str) -> String {
    let mut interfaces: Vec<_> = headers
        .lines()
        .filter_map(|line| line.strip_prefix("extern const struct wl_interface "))
        .filter_map(|rest| rest.strip_suffix(';'))
        .collect();
    // The second header names some of the first's.
    interfaces.sort_unstable();
    interfaces.dedup();
    let enumerations: Vec<_> = headers
        .lines()
        .filter_map(|line| line.split_once("_is_valid(uint32_t value, uint32_t version)"))
        .filter(|(_, rest)| rest.trim_end_matches([' ', '{']).is_empty())
        .map(|(name, _)| name.rsplit(' ').next().expect("one at least"))
        .collect();
    let mut code = String::from("#include \"wayland.h\"\n#include \"xdg-shell.h\"\n");
    code += "static const struct wl_interface *const interfaces[] = {\n";
    for interface in &interfaces {
        writeln!(code, "&{interface},").expect("a text");
    }
    code += "};\nconst struct wl_interface *const *const yuna_interfaces = interfaces;\n";
    code += "const size_t yuna_interface_count = sizeof interfaces / sizeof *interfaces;\n";
    code += "static const struct { const char *name; bool (*is_valid)(uint32_t, uint32_t); } enumerations[] = {\n";
    for name in &enumerations {
        writeln!(code, "{{ \"{name}\", {name}_is_valid }},").expect("a text");
    }
    code += "};\nconst void *const yuna_enumerations = enumerations;\n";
    code += "const size_t yuna_enumeration_count = sizeof enumerations / sizeof *enumerations;\n";
    code
}
