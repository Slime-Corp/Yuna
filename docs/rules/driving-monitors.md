# How Yuna drives the monitors

Concerns: `crates/yuna-kms/src/display.rs`, `crates/yuna-kms/src/display`, `crates/yuna-kms/src/played.rs`, `crates/yuna-kms/tests/display.rs`, `crates/yuna-kms/tests/screens`

`Display`, in `yuna-kms`, is the [backend](outputs.md) of the monitors plugged in, on [the kernel's calls](the-kernels-display.md). A monitor that is
driven has to itself a *CRTC*, the part of the card that gives it its pictures, and that CRTC's primary *plane*, which reads them from memory.

- **The first commit sets every property of every object, and so does the first after another program had the display**: a screen that it turned, its
  colours or its cursor would stay. Yuna's own properties get their value, those that change a picture the one that changes nothing, and the others, the
  driver's or the user's, are left alone. Refused: setting only what Yuna uses. Checked by `what_another_program_left_is_gone_at_the_first_commit`.
- **Past that, a change touches the objects of its own monitor alone**, so that another's game goes on. Checked by
  `a_change_of_one_monitor_leaves_the_others_alone`.
- **A change that darkens a monitor is waited for**: lighting one, its mode, turning it off. Refused: letting it run aside, since every frame given
  meanwhile is refused as busy, and nothing says whether the monitor was lit. Debt until [M2.36](../plan/m2.36-frames-on-a-real-screen.md) gives the display its own thread: the
  loop stands still for it, a second or more.
- **What is wanted of all the monitors is tested in one request**, beside what is driven already: a card may take two modes and not both. Refused,
  less is tried: each monitor at the same size near 60 Hz, then the same without the last one, down to one. What is driven already stays as it is. So is one asked that is dark, which
  keeps its CRTC. What the core does of the answer is [its own page's](monitors-as-outputs.md). Checked by
  `a_set_that_does_not_fit_goes_down_the_ladder` and `a_dark_monitor_is_asked_what_it_can_have`.
- **A CRTC is found for all the monitors together**: not every one can drive every connector, and the first come would take the only one that another can use. Checked by
  `each_monitor_has_a_crtc_that_can_drive_it`.
- **A monitor that left is looked for before the whole state is set**: the kernel may refuse all of it for a connector that is gone. Checked by
  `a_monitor_gone_while_the_display_was_another_s` and `a_monitor_unplugged_while_another_changes_mode`.
- **The kernel shows a frame at the next refresh, whichever it was drawn for**: one drawn for a later refresh is not given yet, and the screen says busy.
  Checked by `a_frame_given_early_waits_for_its_refresh`.
- **When a monitor refreshes is learnt from the flips that the kernel tells**, not from its mode alone, whose rate is known to the thousandth of a hertz. A
  flip is asked for when the core wants it, and else once a second while frames are shown; at rest, none. Refused: an event for each frame, a wake
  that nobody uses. Checked by `refreshes_nobody_asks_of_are_foreseen_still` and `at_rest_nothing_is_to_come`.
- **A flip that does not come within a second is a frame that failed**, and its rule [follows](frames-that-fail.md). The kernel then refuses as busy, for ever, every commit
  that does not wait; one that is waited for has it give the flip up, after ten seconds or twenty. So the next frame sets the monitor's whole state again. Checked by
  `a_flip_that_never_comes`.
- **A frame refused has the monitor's whole state set again by the next one**: the kernel's may not be what Yuna thinks. Checked by
  `a_frame_refused_then_taken`.
- **`EACCES` is no refusal: another program has the display.** No frame is given to it until the session says that it is back. Checked by
  `a_display_taken_back_then_given_again`.
- **A monitor that the kernel refuses is turned off**, rather than left at its old mode, and counts for nothing when another asks for something. Checked by
  `a_mode_that_the_kernel_refuses`.
- **Once it is back, what the kernel takes is lit, in the order of the outputs**, and the others have their frames refused: one that fits no more must not
  keep all dark. Checked by `a_display_that_is_back_with_room_for_less`.
- **A link that fails is made again when the kernel tells of a change**: it turns the monitor dark and leaves it so. Checked by `a_link_that_failed_is_made_again`.
- **Whatever may change what can be driven is told once**, for the core to ask again: a connector that changed, a refusal, the display that is back. A monitor refused as it is opened is
  not: the core has its answer, and would ask the same without end. Checked by `a_monitor_refused_as_it_opens`.
- **A card that does not answer, or a connector, says nothing of its monitors**: none is taken for unplugged. Checked by `a_card_that_is_not_read_loses_no_monitor`.
- **At another rate, a monitor keeps its picture**: nothing else would draw it again. Checked by `a_monitor_keeps_its_picture_at_another_rate`.
- **The display looks by itself when it is told that a monitor was plugged in or out**, as the core asks it what changed; one file tells of that and of the flips. Checked by
  `a_display_looks_by_itself_once_it_is_told`.
- **What is made is let go of**: a buffer's handle once its framebuffer exists, a mode's blob once it is committed, a framebuffer once its monitor shows
  another. Checked by `a_display_leaves_nothing_behind`.
- **The played kernel refuses what a real one does**, as read in the kernel's code, and the strictest driver's way where they differ. The same steps run on it and, in
  [the test machine](test-machine.md), on the real one (`crates/yuna-kms/tests/calls/steps.rs`, and `crates/yuna-kms/tests/screens/steps.rs` for what a display owes the core): a played kernel that is kinder proves nothing. No shipped program runs on it.
- **Not driven**: an interlaced mode, a rate that varies, a headset, which says that it is no desktop's. Checked by
  `a_headset_and_interlaced_modes_are_not_driven`.

## Not built yet

- **The pictures**: each monitor shows one black buffer until [M2.36](../plan/m2.36-frames-on-a-real-screen.md) draws in the real ones. Until [M2.35](../plan/README.md) no program of
  Yuna's runs on `Display`.
