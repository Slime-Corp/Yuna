//! Writes C's own account of what `yuna_kms::uapi` lists, once against the kernel's headers and once against libdrm's
//! copy of them, compiles both, and links libdrm and libdisplay-info. A name that a header lacks does not compile. Nor does
//! a function of libgbm or libudev whose types are not those that Yuna wrote, nor a number of theirs.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::Command;

use yuna_kms::libraries::{Function, GBM_FUNCTIONS, GBM_NUMBERS, UDEV_FUNCTIONS};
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
    let libraries = out.join("libraries.c");
    std::fs::write(&libraries, declared()).expect("room for a file");
    run(Command::new("cc")
        .args(["-std=c11", "-Werror", "-fsyntax-only"])
        .args(["-I", &from_the_shell("YUNA_LIBGBM_HEADERS")])
        .args(["-I", &from_the_shell("YUNA_LIBUDEV_HEADERS")])
        .args(["-I", &from_the_shell("YUNA_LIBDRM_HEADERS")])
        .arg(libraries));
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

/// Each function of libgbm and libudev that Yuna calls, pointed to by the type that Yuna gives it; each number.
fn declared() -> String {
    let mut code =
        String::from("#include <gbm.h>\n#include <drm_fourcc.h>\n#include <libudev.h>\n");
    let gbm = [("Device", "struct gbm_device"), ("Object", "struct gbm_bo")];
    let udev = [
        ("Context", "struct udev"),
        ("Monitor", "struct udev_monitor"),
        ("Device", "struct udev_device"),
    ];
    for (functions, pointed) in [(GBM_FUNCTIONS, &gbm[..]), (UDEV_FUNCTIONS, &udev[..])] {
        for Function {
            name,
            arguments,
            result,
        } in functions
        {
            let arguments: Vec<String> = arguments.iter().map(|it| in_c(it, pointed)).collect();
            let arguments = match &arguments[..] {
                [] => "void".to_owned(),
                some => some.join(", "),
            };
            let result = in_c(result, pointed);
            writeln!(code, "{result} (*yuna_{name})({arguments}) = {name};").expect("a text");
        }
    }
    for (name, number) in GBM_NUMBERS {
        writeln!(code, "_Static_assert({name} == {number}ull, \"{name}\");").expect("a text");
    }
    code.push_str("_Static_assert(sizeof(union gbm_bo_handle) == 8, \"a handle\");\n");
    code.push_str("_Static_assert(sizeof(dev_t) == 8, \"a device's number\");\n");
    code
}

/// C's name of Rust's type `name`, where `pointed` are the structures that Yuna only points to.
fn in_c(name: &str, pointed: &[(&str, &str)]) -> String {
    if let Some(of) = name.strip_prefix("*mut ") {
        return format!("{} *", in_c(of, pointed));
    }
    if let Some(of) = name.strip_prefix("*const ") {
        return format!("const {} *", in_c(of, pointed));
    }
    let known = [
        ("", "void"),
        ("c_void", "void"),
        ("c_char", "char"),
        ("c_int", "int"),
        ("u32", "uint32_t"),
        ("u64", "uint64_t"),
        ("Handle", "union gbm_bo_handle"),
    ];
    let mut all = pointed.iter().chain(&known);
    let found = all.find(|(rust, _)| *rust == name);
    found
        .unwrap_or_else(|| panic!("no type of C for {name}"))
        .1
        .to_owned()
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
