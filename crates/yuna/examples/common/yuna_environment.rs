//! What the measures that start a `yuna` have it draw with.

use std::process::Command;

use crate::common::shell_variable;

/// Gives `yuna`, whose environment is cleared, what it draws with and its keymaps, from the shell:
/// Vulkan's loader with Mesa's driver for the processor, or all of Mesa's with `gpu`, none of the
/// machine's layers, and the EGL that Xwayland draws X11's windows with on a GPU.
pub fn draw_with_the_shells_mesa(yuna: &mut Command, gpu: bool) -> Result<(), String> {
    let drivers = if gpu {
        "YUNA_VULKAN_DRIVERS"
    } else {
        "YUNA_LAVAPIPE_ICD"
    };
    yuna.env("VK_DRIVER_FILES", shell_variable(drivers)?)
        .env("VK_LOADER_LAYERS_DISABLE", "~implicit~");
    for name in [
        "LD_LIBRARY_PATH",
        "__EGL_VENDOR_LIBRARY_FILENAMES",
        "XKB_CONFIG_ROOT",
    ] {
        yuna.env(name, shell_variable(name)?);
    }
    Ok(())
}
