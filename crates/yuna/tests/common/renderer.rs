//! What the tests' `yuna` draws with: Mesa's driver for the processor, lavapipe.

use std::process::Command;

/// Has `yuna`, a command that starts `yuna --headless` or `yuna mcp`, draw on the processor: with
/// the shell's lavapipe and no other driver, so that none opens a GPU, and with none of the
/// machine's own Vulkan layers. The shell sets the same for the compositors a test starts in its
/// own process; here it is set whatever the test's own environment, or the one it clears.
pub fn draw_on_the_processor(yuna: &mut Command) {
    let lavapipe = std::env::var("YUNA_LAVAPIPE_ICD")
        .unwrap_or_else(|_| panic!("YUNA_LAVAPIPE_ICD: run inside `nix develop`"));
    yuna.env("VK_DRIVER_FILES", lavapipe)
        .env("VK_LOADER_LAYERS_DISABLE", "~implicit~");
}
