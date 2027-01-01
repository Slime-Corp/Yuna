# How windows are arranged when nobody asked

Concerns: `crates/yuna-layout/src/lib.rs`, `crates/yuna-layout/src/layout.rs`, `crates/yuna-layout/src/scrolling.rs`, `crates/yuna-layout/src/floating.rs`, `crates/yuna-core/src/compositor.rs`, `crates/yuna-mcp/src/seats.rs`,
`crates/yuna/tests/headless/tiling.rs`, `crates/yuna-bench/src/parity/scenario.rs`, `crates/yuna-motion/examples`,
`crates/yuna-motion/src/arrangement.rs`, `crates/yuna-motion/tests/allocations.rs`

`(owner)`: the owner decided it, and alone changes it.

- **A new workspace tiles in dwindle, on the desktop and on agents' seats alike (owner).** A window alone takes the whole
  output less the gaps, and each one after splits the focused one. Refused: scrolling columns, the default until 2026-12-29. A
  window alone took half of the width, and an agent asked for an output of 2,800 pixels to see one program as wide as its
  user does. They stay a workspace's choice, `set_tiling`, and the desktop's own default can be set
  by [the configuration](configuration.md#how-it-is-written) once it is read. Checked by
  `a_window_alone_fills_the_output_and_a_second_shares_it`.
- **In scrolling columns, a column alone fills the output less the gaps (owner).** Beside another it has its own width, half
  by default, and it fills again once alone again. A width that its user gives it while it is alone holds for as long as it
  is: minimised and back, fullscreen and back, moved to an empty workspace; floating it, or a turn in dwindle, ends the choice. Leaving full width,
  at its user's request or its program's, gives it its own. Its window is told so at its first configure. Refused: niri's rule, a column at
  its own width always, which leaves half of the screen empty beside one window. Checked by
  `a_column_alone_fills_the_output_and_takes_its_own_width_back_beside_another` and the scenarios after it.
- **A window wider than its column because it was drawn for more room counts at the width it is asked, before its client
  answers.** It filled the output and another column comes, it leaves fullscreen, or it opens
  drawn at the size it was told while the output was empty; not yet when it leaves full width ([debt](../debt.md)). Its picture is cut to that width until then,
  as in dwindle. A client that answers with its old width is placed by it. Refused: placing it by the width it is about to
  leave, as any other change of width, which slides it out of view and, with windows opened together, leaves half of the
  screen empty for good; and showing all the columns that fit after a commit, which moves the view when nothing asked. Checked
  by `crates/yuna-layout/tests/scenarios/lone_column.rs` and
  `two_windows_started_together_in_columns_both_show_from_their_first_frame`.
- **A floating window stays above the parent it names**, and above that one's own, if they float on the same workspace: a parent raised
  takes its dialogs up with it, in their order. A dialog under its parent is a program that seems not to answer. A pinned parent alone
  comes above a dialog that is not: it shows over every workspace. Once the focused one closes, the focus goes back to the floating window that
  had it last, not to the one on top. Checked by `a_floating_window_stays_above_the_parent_it_names`,
  `a_dialog_stays_above_the_parent_of_its_minimised_parent` and
  `the_focus_goes_back_to_the_window_that_had_it_not_to_the_one_on_top`.
- **An agent may ask for a seat whose windows float: `floating` of `seat create` (owner).** Each then opens at the size its
  program chooses, as on most desktops. Refused as the default: windows cover each other, and Yuna does not press by its name an
  element under another window. It is given once, with the seat: no call after it carries more
  words for an agent to pay. Checked by
  `a_seat_created_floating_opens_windows_at_their_own_size`.
- **X11 windows tile on such a seat too**, as with `--floating`
  ([ADR-0169](../adr/0169-floating-an-agents-seat-whose-windows-float-at-their-own-size.md)); the tool's description says
  "Wayland windows".
- **A test or a measure whose figures need columns asks for them.** The parity script asks both of its builds, so that they
  draw one scene whatever their defaults. There, as in a story whose window must leave room beside it, the window has a
  maximum width, as its program would give it. The random requests, the traces of the protocol and the real programs run on the
  default, which is what users meet.
- **Reading a window's state searches nothing, and following the layout copies nothing.** The state is held with the window's record, written at
  the end of each operation, which notes the windows it changed for: who tells them (events, agents) asks for these, and guesses none. What a frame or an
  arrangement needs is read into memory kept from the one before, so that following a change allocates nothing once warm;
  only the operation itself may. Refused: a caller that keeps its own list of the windows another's operation may change, which each
  new operation could make wrong. Checked by `the_windows_whose_state_an_operation_changed_are_told_once`,
  `crates/yuna-motion/tests/allocations.rs` and `Layout::check_invariants`.

What each layout does is in [ADR-0110](../adr/0110-the-layouts-and-their-behaviours.md) and the others that
[the table of ADRs](../adr/README.md#topics-without-a-page) names, not checked against the code here.
