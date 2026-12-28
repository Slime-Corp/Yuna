- A capture holds up no frame: the GPU copies the picture after the frame that it shows, and a thread of
  its own writes it out. MCP's `rest` counts its answers as `capture_copied`.
- `ext-image-copy-capture-v1` and `wlr-screencopy` tell what changed since the client's last copy,
  rather than the whole picture each time.
