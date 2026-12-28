- Yuna draws with its own Vulkan renderer, on the processor through Mesa's lavapipe or on a GPU with
  `--gpu`, where Smithay's OpenGL ES renderer drew: a frame on the processor costs 5 to 13 times less
  of its time. It needs a Vulkan 1.3 driver, which its Nix package brings; without one it says so and
  stops (ADR-0233).
