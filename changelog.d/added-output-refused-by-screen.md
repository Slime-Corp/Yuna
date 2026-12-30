- An output added or configured may be refused by its screen: the IPC socket answers the reason `output_refused_by_screen`,
  and `yuna mcp`'s `outputs` an error, both "invalid output: its screen refuses it: …". The virtual outputs of
  `yuna --headless` and `yuna mcp` take every mode, and never give it.
- `yuna mcp`'s `rest` names a new source, `screen`: an output's screen that woke Yuna, a monitor unplugged. No virtual output
  does.
