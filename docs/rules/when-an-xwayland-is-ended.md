# When an Xwayland is ended

Concerns: `crates/yuna-core/src/xwayland/mod.rs`, `crates/yuna-xwm/src/owed.rs`

Every X11 program of a seat ends with its Xwayland, and what the user did not save goes with them.

- **One that computes is slow, not hung: it is left a minute to answer, `LONGEST_ANSWER`.** Its manager waits on it, and Yuna's commands on
  the manager. One that neither touched the processor nor waited for the disk between two looks a second apart is hung, and ends after `MANAGER_STALL` as before: the kernel
  tells (`Work`). Five thousand windows opened at once kept an Xwayland at work for 17 s on a loaded machine, and it was ended at 11 s.
  Refused: a longer wait for all, since a hung one keeps its programs frozen meanwhile; to go by what it sends, since it says nothing
  while it destroys the windows of a program that ends. Checked by `an_xwayland_that_computes_for_long_is_not_taken_as_stalled` and
  `a_stalled_managers_xwayland_ends_and_the_next_program_gets_a_new_one`, the minute by
  `a_stall_is_looked_at_again_while_xwayland_works_for_a_minute_at_most`.
- **The kernel tells that Xwayland works, not that it works for its manager.** A manager that would never be answered, a program holding the
  server for itself (`GrabServer`), is so left the minute too as long as any X11 program draws. Accepted: a minute frozen costs less than
  programs closed for being many.
- **What Yuna owes its manager past the bound ends it at once**, at work or not: the memory is all programs'. Checked by
  `a_manager_owed_past_its_bound_ends_its_xwayland_and_the_next_program_gets_a_new_one`.

This page was written with M2.17. How it starts, and how its other ends are met, is in
[ADR-0067](../adr/0067-one-xwayland-per-seat-on-demand-behind-a-cookie.md) and
[ADR-0080](../adr/0080-what-survives-a-failure-and-yunas-own-panics.md).
