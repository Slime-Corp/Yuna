# What activates a window

Concerns: `crates/yuna-core/src/activation.rs`, `crates/yuna-core/src/activation`, `crates/yuna-wayland/src/activation.rs`

A program asks a token through `xdg-activation-v1`, then it, or the program that it starts, asks with the token that a window be
activated. What the layout does of it is [ADR-0110](../adr/0110-the-layouts-and-their-behaviours.md)'s.

- **Only a token that answers the user gives the focus**: asked for a surface that lives, with the serial of what the user did last
  there, less than 10 s before. With any other that Yuna still keeps the window is only marked urgent, and so it is while a fullscreen
  window holds the screen: no program takes a game's. Checked by `a_token_without_a_serial_only_marks_the_window_urgent` and
  `a_fullscreen_window_keeps_the_focus_and_the_other_turns_urgent`.
- **A token is used once, by whoever names it**, an X11 window by its startup id included: a launcher hands it to the program that it starts, and may
  leave before. So it is 128 random bits, that no other program guesses. Checked by `a_token_is_used_once_and_by_its_exact_text`.
- **A token used, pushed out or never given does nothing**, not even mark the window urgent. A program is to forget the token that it was
  started with; one that does not leaves it to its own children, and each of them would be marked urgent for nothing. Checked by
  `a_valid_token_moves_the_focus_at_the_next_boundary`, `the_tokens_of_clients_gone_are_bounded_the_oldest_forgotten` and
  `a_token_is_used_once_and_by_its_exact_text`.
- **An activation of a window not shown yet waits for it**, and is judged as it shows: its token may have expired meanwhile. Checked by
  `an_activation_waiting_for_its_window_expires_with_its_token`.
- **Kept tokens are bounded by client, never by time**: 64 for each, and 256 for all those that left, the oldest pushed out. Refused: a
  timer that forgets the expired ones, which would wake Yuna at rest. Checked by `a_client_keeps_its_64_newest_tokens` and
  `the_oldest_tokens_of_clients_gone_go_first`.

This page was written with M2.15.
