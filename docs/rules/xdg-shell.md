# What programs say of their windows

Concerns: `crates/yuna-core/src/xdg_shell`, `crates/yuna-core/src/shell.rs`, `crates/yuna-wayland/src/xdg_shell.rs`,
`crates/yuna-wayland/src/wayland_rs/xdg_shell.rs`, `crates/yuna-wayland/src/xdg_foreign.rs`

`xdg-shell`, with `xdg-decoration`, `xdg-dialog` and `xdg-foreign`, which add to its windows, in one [protocol module](protocol-modules.md).
Where windows go is the layout's; [menus have their page](popups.md).

- **A window is known by its surface; its other objects only lead there.** Once one of them is gone, what is left asks for nothing, and
  is no error: programs end in any order. A menu asked on a window whose surface is gone is dismissed. Checked by
  `nothing_is_left_of_what_is_gone` and `a_popup_on_a_window_without_its_surface_is_dismissed`.
- **An error is told on the object, by the name and at the request that the protocol gives it.** One of a commit is found before the
  commit is taken. Not told: a `wl_surface` destroyed before its window, which toolkits do as they end; a largest size
  under the smallest, which Yuna can bear. Checked by `protocol_breaches_end_their_client_alone`.
- **A commit answers the configure acknowledged before it was asked**, though it applies later, once its picture is drawn. The serial
  goes with the commit's other state. Refused: the last one acknowledged as the commit applies, which would take an old picture for the
  answer to a new size. Checked by `a_commit_answers_the_configure_acknowledged_before_it`.
- **A program that acknowledges nothing is told 64 configures at most, then the last one owed**, once it acknowledges one. The first of
  a window or a menu unmapped passes the bound: its client may answer none of the others, and waits for that one. Refused:
  ending it, since a program busy for a second looks the same; and remembering them all. Checked by
  `the_configures_that_wait_are_bounded` and `configures_past_the_bound_are_told_once_one_is_answered`.
- **A window unmapped starts again as a new one**: its texts, sizes and parent forgotten, and a first configure waited for. The configures
  already on their way stay good to acknowledge, since its client cannot tell them from that first one. Its children go to
  its parent. Checked by `an_unmapped_window_starts_again` and `a_window_is_never_above_itself`.
- **The server decorates, whatever a program asks, and draws no title bar.** Each of its requests is answered by a configure, which the
  protocol promises: some wait for it. Checked by `a_decoration_is_told_the_mode_at_each_request`.
- **A window may have its parent in another program** (`xdg-foreign`), as a file chooser does. The handle that the other gives is 128
  random bits, which nothing guesses: who was not given it cannot come above that window. One that names nothing, or no more, is told
  so, and is no error; nor is a parent that would close a circle, which the client cannot know. Checked by
  `a_file_chooser_of_another_program_stays_above_the_window_that_asked_for_it`.
- **A parent named once the window is open counts**, wherever the name comes from, but the window stays where it is, tiled if it was:
  only one that opens is placed by its parent. Refused: floating it then, which would pull a window from under its user.
