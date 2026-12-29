//! The official descriptions, from the folders that the development shell names: every one is understood, and the
//! repository holds the code of those that Yuna has.

use std::path::{Path, PathBuf};

use yuna_wayland_generator::{Protocol, check_references, generate, write};

#[test]
fn the_repository_holds_what_the_descriptions_say() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (path, code) in generate().unwrap_or_else(|error| panic!("{error}")) {
        let held = std::fs::read_to_string(root.join(path)).unwrap_or_default();
        assert!(
            held == code,
            "{path} is not what its description says: `cargo run -p yuna-wayland-generator` writes it"
        );
    }
}

/// Every description under `folder`, by path.
fn descriptions(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let entries = std::fs::read_dir(folder)
        .unwrap_or_else(|error| panic!("{}: {error}", folder.display()))
        .map(|entry| entry.expect("an entry").path());
    for path in entries {
        if path.is_dir() {
            found.extend(descriptions(&path));
        } else if path.extension().is_some_and(|extension| extension == "xml") {
            found.push(path);
        }
    }
    found.sort();
    found
}

#[test]
fn every_official_description_is_understood() {
    let folder = |name: &str| {
        let folder = std::env::var_os(name).unwrap_or_else(|| panic!("`nix develop` sets {name}"));
        PathBuf::from(folder)
    };
    let mut paths = vec![folder("YUNA_WAYLAND_XML").join("wayland.xml")];
    paths.extend(descriptions(&folder("YUNA_WAYLAND_PROTOCOLS")));
    // The core and wayland-protocols 1.50's: fewer would mean that the folder changed its shape.
    assert!(paths.len() >= 59, "{} descriptions", paths.len());
    let protocols: Vec<_> = paths
        .iter()
        .map(|path| {
            let text = std::fs::read_to_string(path).expect("read");
            Protocol::read(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        })
        .collect();
    let others: Vec<_> = protocols.iter().collect();
    for (path, protocol) in paths.iter().zip(&protocols) {
        let path = path.display();
        check_references(protocol, &others).unwrap_or_else(|error| panic!("{path}: {error}"));
        write(protocol, &others).unwrap_or_else(|error| panic!("{path}: {error}"));
    }
}
