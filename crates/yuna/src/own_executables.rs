//! Where Yuna's other executables are: `yuna-init`, which starts an agent's programs, and
//! `yuna-keymap`, which reads a client's keymap.

use std::io;
use std::path::PathBuf;

/// Where `name` is: beside Yuna's executable, or, in a debug build alone, in the nearest folder above
/// it, for a test's binary, which cargo builds in a folder under `target/<profile>/`, where it puts the
/// programs. A release build looks beside its executable alone, as an installed Yuna's must. The
/// error names the path beside the executable.
pub(crate) fn own_executable(name: &str) -> io::Result<PathBuf> {
    let beside = yuna_process::beside_current_exe(name);
    #[cfg(debug_assertions)]
    if beside.is_err() {
        let executable = std::env::current_exe()?;
        let above = executable.ancestors().skip(2);
        let mut built = above.map(|folder| folder.join(name));
        if let Some(built) = built.find(|path| path.is_file()) {
            return Ok(built);
        }
    }
    beside
}
