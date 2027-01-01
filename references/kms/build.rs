//! Writes C's own account of what `yuna_kms::uapi` lists, once against the kernel's headers and once against libdrm's
//! copy of them, compiles both, and links libdrm and libdisplay-info. A name that a header lacks does not compile.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::Command;

use yuna_kms::uapi::{NUMBERS, STRUCTURES};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets it"));
    let mut objects = Vec::new();
    for (whose, variable) in [
        ("kernel", "YUNA_LINUX_HEADERS"),
        ("libdrm", "YUNA_LIBDRM_HEADERS"),
    ] {
        let source = out.join(format!("{whose}.c"));
        let object = out.join(format!("{whose}.o"));
        std::fs::write(&source, account(whose)).expect("room for a file");
        // The system's own headers come after: none of theirs is read in the place of one that is missing.
        run(Command::new("cc")
            .args([
                "-std=c11",
                "-Werror",
                "-fPIC",
                "-I",
                &from_the_shell(variable),
                "-c",
            ])
            .arg(source)
            .arg("-o")
            .arg(&object));
        objects.push(object);
    }
    run(Command::new("ar")
        .arg("crs")
        .arg(out.join("libyuna_account.a"))
        .args(objects));
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=yuna_account");

    for (library, variable) in [
        ("drm", "YUNA_LIBDRM"),
        ("display-info", "YUNA_LIBDISPLAY_INFO"),
    ] {
        let folder = from_the_shell(variable);
        println!("cargo:rustc-link-search=native={folder}");
        println!("cargo:rustc-link-lib=dylib={library}");
        println!("cargo:rustc-link-arg=-Wl,-rpath,{folder}");
    }
}

/// An array of numbers in the order that the tests read: each structure's size, then the offset and the size of each of
/// its fields; then each number.
fn account(whose: &str) -> String {
    let mut code = String::from("#include <stddef.h>\n#include \"drm.h\"\n");
    writeln!(code, "const unsigned long long yuna_{whose}_account[] = {{").expect("a text");
    for structure in STRUCTURES {
        let name = structure.name;
        writeln!(code, "sizeof(struct {name}),").expect("a text");
        for field in structure.fields {
            // `type` is a word of Rust's, written `r#type` there.
            let field = field.name.trim_start_matches("r#");
            writeln!(
                code,
                "offsetof(struct {name}, {field}), sizeof(((struct {name} *)0)->{field}),"
            )
            .expect("a text");
        }
    }
    for (name, _) in NUMBERS {
        writeln!(code, "{name},").expect("a text");
    }
    writeln!(code, "}};\nconst size_t yuna_{whose}_count = sizeof yuna_{whose}_account / sizeof *yuna_{whose}_account;")
        .expect("a text");
    code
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
