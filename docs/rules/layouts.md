# How windows are arranged when nobody asked

Concerns: `crates/yuna-layout/src/lib.rs`, `crates/yuna/src/compositor.rs`, `crates/yuna/src/mcp/seats.rs`,
`crates/yuna/tests/headless/tiling.rs`, `crates/yuna-bench/src/parity/scenario.rs`, `crates/yuna-motion/examples`

`(owner)`: the owner decided it, and alone changes it.

- **A new workspace tiles in dwindle, on the desktop and on agents' seats alike (owner).** A window alone takes the whole
  output less the gaps, and each one after splits the focused one. Refused: scrolling columns, the default until 2026-12-29. A
  window alone took half of the width, and an agent asked for an output of 2,800 pixels to see one program as wide as its
  user does. They stay a workspace's choice, `set_tiling`. Checked by
  `a_window_alone_fills_the_output_and_a_second_shares_it`.
- **An agent may ask for a seat whose windows float: `floating` of `seat create` (owner).** Each then opens at the size its
  program chooses, as on most desktops. Refused as the default: windows cover each other, and Yuna does not press by its name an
  element under another window. It is given once, with the seat: no call after it carries more
  words for an agent to pay. Checked by
  `a_seat_created_floating_opens_windows_at_their_own_size`.
- **X11 windows tile on such a seat too**, as with `--floating`
  ([ADR-0169](../adr/0169-floating-an-agents-seat-whose-windows-float-at-their-own-size.md)); the tool's description says
  "Wayland windows".
- **A test or a measure whose figures need columns asks for them.** The parity script asks both of its builds, so that they
  draw one scene whatever their defaults. The random requests, the traces of the protocol and the real programs run on the
  default, which is what users meet.

What each layout does is in [ADR-0110](../adr/0110-the-layouts-and-their-behaviours.md) and the others that
[the table of ADRs](../adr/README.md#topics-without-a-page) names, not checked against the code here.
