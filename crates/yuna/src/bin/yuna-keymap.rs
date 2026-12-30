//! `yuna-keymap`: reads the keymap that a client gives its virtual keyboard, and ends. Yuna starts
//! it, beside its own executable, for each; it is not run by hand
//! ([the rules](../../../../docs/rules/keyboards.md)). Its logic is `yuna_input::run_yuna_keymap`.

fn main() -> std::process::ExitCode {
    yuna_input::run_yuna_keymap()
}
