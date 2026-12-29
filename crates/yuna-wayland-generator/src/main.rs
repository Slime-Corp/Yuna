//! Writes Yuna's code of the Wayland protocols that it has, from their official descriptions.
//!
//! `cargo run -p yuna-wayland-generator`, from anywhere in the repository, in the development shell.

use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let written = yuna_wayland_generator::generate().and_then(|files| {
        for (path, code) in files {
            // Whole or not at all: the crate that holds the file is built from it.
            let (path, partial) = (root.join(path), root.join(format!("{path}.new")));
            std::fs::write(&partial, code)
                .and_then(|()| std::fs::rename(&partial, &path))
                .map_err(|error| format!("{}: {error}", path.display()))?;
        }
        Ok(())
    });
    match written {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
