# Which monitors are lit, and how

Concerns: `crates/yuna-core/src/monitors.rs`, `crates/yuna-kms/src/display/fitting.rs`, `crates/yuna/tests/headless/monitors.rs`

On a display, Yuna's outputs are the monitors plugged in. The core asks its [backend](outputs.md) what is there, each time it says that something changed;
how the kernel is made to drive them is in [a page of its own](driving-monitors.md).

- **The core goes from what is there to what should be**, each time anew, rather than act on "one came" or "one left". A change missed, or two come at once, is made up
  for by the next look. Checked by `whatever_happens_to_the_display_its_monitors_are_lit_in_the_end`.
- **No command adds nor removes an output there**: it is refused, and says why. A mode and a scale may be asked, as of any output. Checked by
  `yuna_starts_on_the_monitors_plugged_in`.
- **A monitor is known by its connector**, as the user's settings name it. Another one in the same place is another output. Checked by `a_monitor_replaced_by_another_is_another`.
- **A monitor set `off` counts as unplugged, unless no other can be lit**: then it is, with a warning. A laptop whose only other screen leaves, or is refused, must not go dark for
  good. What it takes of the card is counted for nothing when another comes, and it leaves before that one is lit. Checked by `a_monitor_set_off_is_dark_unless_it_is_alone`,
  `a_monitor_set_off_leaves_all_its_room` and `a_monitor_set_off_replaces_one_that_is_refused`.
- **Without settings, a monitor runs at the mode it prefers.** One asked for a rate gets its nearest, and for a size that it has not, the mode it prefers. Checked by
  `a_mode_asked_is_the_nearest_that_the_monitor_has`.
- **Without a scale asked, its size gives one**: the quarter that is nearest to 100 pixels an inch for each step of 1, or to 130 under 20 inches, which is a laptop's, looked at from nearer; never
  under 1. So a 32-inch 4K monitor gets 1.5, and a 24-inch one of 1920 × 1080 gets 1. A size that cannot be true counts as none, which gives 1. Checked by
  `a_scale_is_found_from_a_monitors_size`.
- **A monitor is where its user puts it, whichever came first; the others are in a row, on the right of those.** One put over another goes to that row, with a warning. All are placed again at each
  change. Refused: placing a monitor only as it comes, where the order in which cables are plugged in decides. Checked by `monitors_stand_where_their_user_puts_them`.
- **When not all can be driven, those that the user names come first**, in the order of the file, then the others. Checked by `the_monitors_that_the_user_names_come_first`.
- **A monitor lit stays as it is when another comes**: a game on it must not fall to 60 Hz because a television was plugged in. The one that comes gets what is left, or stays dark.
  **One that was slowed for want of room gets its rate back when another leaves**, and only then: a change of rate turns it dark for a moment, which nothing that the user did would explain.
  Checked by `a_monitor_slowed_gets_its_rate_back_once_another_leaves`.
- **A monitor that the kernel refuses as it runs gets what it takes instead**: the same size near 60 Hz. One that it takes at nothing loses its output while another is lit, or its windows
  would be where nobody sees them; it is asked for again at the next change. While none is lit, they keep their outputs, and are tried as any [whose frames fail](frames-that-fail.md). So are the monitors when none could be opened: no output is left whose frame would be. Checked by
  `no_monitor_opened_is_asked_again`,
  `a_monitor_refused_as_it_runs_gets_less_then_leaves`, `a_monitor_that_stays_dark_keeps_no_window` and `a_monitor_refused_for_good_is_not_asked_for_ever`.
- **What the system tells is not what a refusal tells** (`Changed`): after the first, each output that is dark or failing is tried anew, however many times it was; after the second,
  that would never end. Checked by the same and by `a_monitor_refused_as_it_opens_is_not_asked_for_ever`.
- **Nothing is looked at while another program has the display**: all of it is once it is back. Checked by `a_display_that_is_back_with_room_for_less_drives_all_slower`.

## Not built yet

- **The workspaces of a monitor that returns go back to it**: Stage 2c. Until then they stay where they went, and the window is found there.
- **A monitor turned by its settings**: [M2.36](../plan/m2.36-frames-on-a-real-screen.md). **HDR and a rate that varies**: Stages 5 and 4; asked of a monitor, they are refused.
- **The user's file reaches a display**: [M2.35](../plan/m2.35-first-light.md). Until then only the tests give settings to one.
