//! The names of a protocol, as Rust writes them.

/// The words that Rust keeps, which `r#` allows as names.
const KEPT: [&str; 48] = [
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "do", "dyn",
    "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl", "in", "let",
    "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref", "return",
    "static", "struct", "trait", "true", "try", "type", "typeof", "unsafe", "unsized", "use",
    "virtual", "where", "while", "yield",
];

/// The words that nothing allows as names.
const KEPT_ALWAYS: [&str; 5] = ["Self", "_", "crate", "self", "super"];

/// A name in lower case, of a module or a field.
pub(crate) fn plain(name: &str) -> String {
    allowed(name.to_ascii_lowercase())
}

/// A name of a type or of one of its variants: `invalid_scale` is `InvalidScale`.
pub(crate) fn camel(name: &str) -> String {
    let words = name.split('_').map(|word| match word.split_at_checked(1) {
        Some((first, rest)) => first.to_ascii_uppercase() + rest,
        None => String::new(),
    });
    allowed(words.collect())
}

/// A name in capitals, of a constant.
pub(crate) fn capitals(name: &str) -> String {
    allowed(name.to_ascii_uppercase())
}

fn allowed(name: String) -> String {
    if name.is_empty() {
        // Of a name that is underscores alone.
        "__".to_owned()
    } else if KEPT.contains(&&*name) {
        format!("r#{name}")
    } else if KEPT_ALWAYS.contains(&&*name) {
        format!("{name}_")
    } else if name.starts_with(|first: char| first.is_ascii_digit()) {
        format!("_{name}")
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_always_one_that_rust_takes() {
        assert_eq!(plain("type"), "r#type");
        assert_eq!(plain("self"), "self_");
        assert_eq!(plain("wl_surface"), "wl_surface");
        assert_eq!(camel("invalid_scale"), "InvalidScale");
        assert_eq!(camel("flipped_90"), "Flipped90");
        assert_eq!(camel("90"), "_90");
        assert_eq!(camel("self"), "Self_");
        assert_eq!(camel("_"), "__");
        assert_eq!(plain("_"), "__");
        assert_eq!(capitals("top_left"), "TOP_LEFT");
        assert_eq!(capitals("2x"), "_2X");
    }
}
