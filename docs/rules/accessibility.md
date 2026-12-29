# What a program is told so that its elements can be read

Concerns: `crates/yuna/src/mcp/accessibility/session.rs`

`(owner)`: the owner decided it, and alone changes it.

- **Yuna tells every program started with accessibility that a screen reader runs (owner)**, as well as that accessibility is
  on: the agent that reads the tree is one. Some versions of AccessKit wait for the first, others for the second, and a
  program that hears neither never joins the bus: its tree is empty, with no error to say why. A program started without
  accessibility is told nothing. Refused: `ScreenReaderEnabled` false, as
  [ADR-0190](../adr/0190-accessibility-a-session-bus-beside-each-seats-chromium-woken-nothing-awake-at-rest.md) had it, since no
  screen reader of the user runs there: egui 0.36's programs could not be read. Checked by
  `get_says_accessibility_is_on_and_a_screen_reader_runs`; no check runs a program with the older AccessKit.

The rest is in the ADRs that [the table](../adr/README.md#topics-without-a-page) names, not checked against the code here.
