//! Writes `docs/configuration.md` from the tables that read the configuration.

fn main() -> std::io::Result<()> {
    let page = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/configuration.md");
    std::fs::write(page, yuna_config::reference())
}
