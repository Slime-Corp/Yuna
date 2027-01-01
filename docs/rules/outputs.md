# What shows an output's frames

Concerns: `crates/yuna-output`, `crates/yuna-headless`, `crates/yuna-clock`, `crates/yuna-core/src/output.rs`,
`crates/yuna-core/src/showing.rs`, `crates/yuna-core/src/presentation.rs`, `crates/yuna-core/src/presentation`,
`crates/yuna-wayland/src/presentation.rs`

An output's *screen* is what shows its frames: a monitor, or something that plays one. A *backend* opens the screens. The
contract between them and the core is `Backend` and `Screen`, in `yuna-output`, whose documentation states it whole.

- **What agents test is what a monitor will run.** The core knows a screen by that contract alone: it never asks which backend
  it has, and `crates/yuna-core/src/compositor.rs` alone names one, where it is chosen. Refused: a path of the headless mode's own,
  shorter for a frame that cannot fail; the desktop's would then be the one that nobody tests. Checked by
  `scripts/check.sh`, whose `rules` step finds the name elsewhere.
- **The contract has the kernel's shape**, read in VKMS, its own virtual screen: one frame waits at a time and a second finds
  the screen busy, any frame may be refused, and the refresh is told after. Refused: a contract that only the virtual
  screens need, to be widened at Stage 2b, when the core would already lean on what a monitor does not promise.
- **The headless tests pass on both headless backends**, unchanged: the virtual screens, and the played ones, which hold a frame and tell
  its refresh as a monitor does. A test may say what only one of them does in its own file alone. Checked by the
  `played-tests` step, and the contract itself, on [the monitors' backend](driving-monitors.md) too, by `crates/yuna-headless/tests/contract.rs`.
- **No shipped program runs on the played screens**: only a debug build reads `YUNA_PLAYED_SCREENS`.
- **A screen has no timer, thread or clock.** It says when it will have news, and the core's clock asks then; it wakes the loop
  only for what no one could foresee, a monitor unplugged or a display that is back. So nothing runs at rest, and the manual clock drives any backend.
  Checked by `an_output_unplugged_wakes_yuna_at_rest` and `an_unplugged_screen_wakes_the_core_and_says_so_once`.
- **A frame that a busy screen did not take is given again, not drawn again**, at the next refresh. The output draws no other
  meanwhile, since its image holds that one. After a second it counts as refused, or a screen that never frees itself would
  hold the output for ever. Checked by `a_frame_a_busy_screen_did_not_take_is_given_again` and
  `a_screen_busy_for_a_second_has_refused_the_frame`.
- **A frame refused is a frame that failed**, with [its rule](frames-that-fail.md): nobody is told that it showed, and the output
  is drawn whole again within a second, ten times in a row at most. Checked by
  `a_frame_refused_is_drawn_again_a_second_later` and
  `an_output_whose_plane_is_taken_is_tried_ten_times_then_rests`. So is an image shown again, unchanged, to keep a motion's pace
  under VRR: `an_image_shown_again_is_a_frame_like_any`.
- **A frame that was promised and never showed has failed too**, once its screen gives it up. Yuna asks whether those that
  follow show, and gives up after ten. Checked by `a_frame_that_never_shows_is_drawn_again` and
  `a_screen_that_never_shows_is_tried_ten_times_then_rests`.
- **While another program has the display, no frame fails**: each is lost, none is tried again, and the output is drawn whole once its screen is
  back. Checked by `a_display_taken_back_is_no_failure`.
- **A client that asks when its frame showed is told the refresh it did show at**, not the one hoped for; the record of frames
  follows. Nobody asking, the record keeps the refresh promised: to hear of each frame would wake Yuna once more for each. Checked
  by `a_frame_shown_late_is_told_when_it_showed`. A commit that changes nothing has the same image shown again, and told. Checked by `a_commit_that_changes_nothing_shows_after_the_frame_before_it`.
- **Whoever asks is answered once.** The frame that shows the content takes the question with it, and whatever loses the frame
  answers "never shown", as `TakenFeedback` does when it is dropped: a refusal, an output gone. So does the end of the surface before any
  frame. Asked of a cursor's surface or a drag's icon, it waits for the next content that asks too, or for the surface's end, as with
  Smithay. Refused: a call to discard on each path where a frame is lost, one of which would be forgotten. Checked by
  `feedback_of_a_surface_gone_is_discarded` and `whatever_the_screens_do_each_frame_is_told_once_and_yuna_rests`.
- **A capture tells the refresh promised**, and is given as soon as its frame is drawn. Refused: holding each until the screen
  tells, a refresh or more later for a time that only a late frame changes.
- **A screen that goes takes its output with it**, the seat's last one too: its windows are told at once that they are hidden, and
  wait for the next output. A caller, though, cannot remove its seat's last output. Refused: an output kept without a screen, whose clients would draw for nobody.
  Checked by `the_last_output_unplugged_leaves_its_windows_for_the_next`.
- **A change of mode is applied whole, or not at all.** The screen, the renderer and the layout are asked first; nothing fails
  after them, and a mode refused spends no id. Windows stay where they are, counted at the size they are asked until they
  answer. Refused: removing the output and adding another, which moves every window. Checked by
  `a_mode_the_screen_refuses_changes_nothing` and `outputs_are_configured_whole_or_not_at_all`.
- **The seat's outputs on the right move with an output's edge**, so that none overlaps it; another seat's never move.
- **No two images show at one refresh, and refresh numbers never count back**, through a change of mode or a frame shown late
  either: a client compares them. Checked by `two_frames_never_show_at_one_refresh` and
  `whatever_the_screens_do_each_frame_is_told_once_and_yuna_rests`.
- **Headless, Yuna draws on the processor unless `--gpu` asks for the card**, and never opens a display device. Refused: the card by
  default, which would take frames from the owner's games, and give agents another picture than CI's.

## Not built yet

- **A program on a real screen**: Stage 2b. The core follows [the monitors](monitors-as-outputs.md), on a played kernel alone yet. The colours that a mode carries and the planes
  come with what needs them.

This page was written with M2.22. What clients are told of the outputs is in
[a page of its own](what-clients-know-of-outputs.md); an output's scale and the grid of its pixels are in
[ADR-0187](../adr/0187-coordinate-spaces-a-windows-corner-snapped-once-the-scale-in-120ths.md); when a frame is drawn, in
[ADR-0118](../adr/0118-frames-presentation-times-and-the-clock.md); dmabufs on the processor, in
[ADR-0123](../adr/0123-the-headless-backend-virtual-outputs-llvmpipe-and-dmabufs.md).
