- The GPU copies the picture after the frame it shows. A separate thread waits for the copy and
  writes it out. MCP's `rest` counts its answers as `capture_copied`.
- `ext-image-copy-capture-v1` and `wlr-screencopy` tell what changed since the last successful copy.
  A recorder using `wlr-screencopy` can follow several regions independently.
