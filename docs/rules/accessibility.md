# What a program is told so that its elements can be read

Concerns: `crates/yuna-mcp/src/accessibility/session.rs`, `crates/yuna-mcp/src/dbus`

`(owner)`: the owner decided it, and alone changes it.

- **Yuna tells every program started with accessibility that a screen reader runs (owner)**, as well as that accessibility is
  on: the agent that reads the tree is one. Some versions of AccessKit wait for the first, others for the second, and a
  program that hears neither never joins the bus: its tree is empty, with no error to say why. A program started without
  accessibility is told nothing. Refused: `ScreenReaderEnabled` false, as
  [ADR-0190](../adr/0190-accessibility-a-session-bus-beside-each-seats-chromium-woken-nothing-awake-at-rest.md) had it, since no
  screen reader of the user runs there: egui 0.36's programs could not be read. Checked by
  `get_says_accessibility_is_on_and_a_screen_reader_runs`; no check runs a program with the older AccessKit.
- **A structure that a program sends is read in both ways that programs write it**, `(so)` and `so`, whose bytes are the same: zbus
  writes the second for a program that gives it the structure alone, whose tree would then be empty, again with no error. `uwui-dbus` tells the two apart;
  Yuna asks for either in the three places where it reads one structure. Refused: the first alone, as the specification has it. Checked by
  `a_structure_is_read_in_both_ways_that_programs_write_it`; no check runs such a program.
- **The seats' buses refuse a message that brings a file descriptor to Yuna**, and tell its sender. The system closes the
  descriptors that a reader has no room for as it reads, and closing a TCP socket set to linger waits for as long as its sender chose:
  one program would hold the thread that serves every seat. Refused: none for anyone, since the programs
  of a session bus pass some to each other. Checked by `a_file_descriptor_never_reaches_yuna`.

The rest is in the ADRs that [the table](../adr/README.md#topics-without-a-page) names, not checked against the code here.
