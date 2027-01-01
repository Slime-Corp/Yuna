//! The system's libraries that a real display needs, loaded when one is opened: a Yuna without a screen starts where
//! they are not, and never holds them.

#![expect(
    unsafe_code,
    reason = "a library loaded runs its own code, and its functions have the types that Yuna says"
)]

use yuna_output::Refused;

/// A C library, loaded, with the functions of it that Yuna calls: `$name` holds each as a field, and the library with
/// them. `$name::FUNCTIONS` says what Yuna wrote of each, for `references/kms` to compare with the library's header.
macro_rules! library {
    ($(#[$doc:meta])* struct $name:ident = $file:literal {
        $($function:ident: $symbol:literal = unsafe extern "C" fn($($argument:ty),*) $(-> $result:ty)?,)*
    }) => {
        $(#[$doc])*
        struct $name {
            $($function: unsafe extern "C" fn($($argument),*) $(-> $result)?,)*
            /// The functions are its own: it goes last.
            _library: libloading::Library,
        }

        impl $name {
            pub(crate) const FUNCTIONS: &[$crate::library::Function] = &[
                $($crate::library::Function {
                    name: $symbol,
                    arguments: &[$(stringify!($argument)),*],
                    result: concat!($(stringify!($result))?),
                },)*
            ];

            fn load() -> Result<$name, yuna_output::Refused> {
                let library = $crate::library::open($file)?;
                Ok($name {
                    $($function: $crate::library::function(&library, $file, $symbol)?,)*
                    _library: library,
                })
            }
        }
    };
}
pub(crate) use library;

/// What Yuna wrote of a library's function: its name, and the types of Rust that it takes and gives.
#[derive(Debug)]
pub struct Function {
    /// Its symbol.
    pub name: &'static str,
    /// What it takes.
    pub arguments: &'static [&'static str],
    /// What it gives; empty when nothing.
    pub result: &'static str,
}

/// Loads the library whose file is `name`, where the system finds it.
pub(crate) fn open(name: &str) -> Result<libloading::Library, Refused> {
    // SAFETY: the code that it runs as it is loaded and unloaded is the system's own library's, the one that every
    // compositor loads, which asks nothing of the program.
    let library = unsafe { libloading::Library::new(name) };
    library.map_err(|why| {
        Refused(format!(
            "the library {name}, which a real screen needs: {why}"
        ))
    })
}

/// The function `symbol` of `library`. `F` is the type that its header gives it, which `references/kms` checks.
pub(crate) fn function<F: Copy>(
    library: &libloading::Library,
    name: &str,
    symbol: &str,
) -> Result<F, Refused> {
    // SAFETY: each caller gives a function's type as the header of that library has it, and keeps the library for as long
    // as the function.
    let found = unsafe { library.get::<F>(symbol.as_bytes()) };
    let found = found.map_err(|why| Refused(format!("{symbol}, of the library {name}: {why}")))?;
    Ok(*found)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A system without the library is told which one a real screen lacks.
    #[test]
    fn a_library_that_is_missing_is_named() {
        let why = open("libyuna-has-no-such.so.1").expect_err("there is none");
        assert!(why.0.contains("libyuna-has-no-such.so.1"), "{why:?}");
    }
}
