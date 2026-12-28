- An agent's seat starts whatever `XKB_DEFAULT_LAYOUT` says, in `yuna mcp` and
  `yuna --headless --agent-seat`: a layout that libxkbcommon cannot load stopped it, though its
  keyboard is always `us` (ADR-0234).
