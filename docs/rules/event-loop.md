# What wakes Yuna, and in which order

Concerns: `crates/yuna-loop`, `crates/yuna-clock`, `crates/yuna-core/src/rest.rs`, `crates/yuna-core/src/compositor.rs`, `references/loop`

The *event loop* is where Yuna's main thread sleeps, and what runs once something wakes it. A *source* is one thing that may:
a descriptor, a timer, a wake or a channel from another thread. A *round* is one wait, and all that is done after it. The *rest
auditor* counts what woke Yuna and what made it draw. `(owner)`: the owner decided it, and alone changes it.

## At rest

- **At rest, nothing runs, polls or draws.** The loop's timer in the kernel is set only while a time is waited for, and unset when
  that time no longer counts. Checked by `a_loop_at_rest_is_not_scheduled`, and on the program by
  `applications_run_and_yuna_rests`: ten seconds without a context switch in any of its threads.
- **Every source is inserted with its name**, one of the closed list `Source`, with the seat that it serves: the loop's type takes none
  without. An agent whose Yuna does not rest then reads which part, or which program, wakes it.
- **A source counts once a round**, however many events it had. Refused: a count of each event, which counts messages, not wakes.
- **A client is named without help from the Wayland library**: a second descriptor of its socket, in an epoll of the auditor's own, says
  which clients had something to read. Refused (owner): a fork of wayland-rs for that alone, before Yuna writes its own.
- **Every frame drawn says why**: arming an output's refresh takes its cause.
- **What observes is not counted**: the auditor's own timer, nor that of a `rest` call.
- **The auditor's log is a start option, `--rest-audit`, until `yuna-ipc` can carry a command (owner)**: a line a second at most, and none
  while nothing wakes. Refused: a line always on.

## In a round

- **The sources ready run in the order in which the kernel saw them, then the timers due, the earliest first, then, once the clients'
  requests are read, what Yuna's own clock has due.** Of two timers due at the
  same time, the one armed first (`due_deadlines_come_out_in_order_of_time_then_of_arming`). calloop had this order, but for that last
  case, and Yuna leans on it. Checked by
  `the_same_callbacks_run_in_the_same_order`, which plays random scripts on both; it neither waits nor uses other threads, which
  `yuna-loop`'s own tests do.
- **What a callback changes holds at once.** A source that it removed or disabled does not run, even if it was ready. One that it
  inserted, and a timer that it armed, wait for the next round, or a round might never end. A channel that disables or removes itself gives
  no other message, where calloop gave all that waited. Checked by `a_channel_that_disables_or_removes_itself_gives_no_other_message`.
- **One source never delays another past a round.** Each runs once a round. A channel gives as many messages as it holds, and one more, then waits
  for the next. A descriptor's callback bounds what it reads: the kernel puts it behind the others that are ready. Checked by
  `a_source_that_never_empties_delays_no_other_past_a_round`.
- **A Wayland socket takes 16 connections a round**; one that ends with its sandbox, which has no other round, as many as its seat may
  hold. Checked by `a_burst_of_connections_delays_no_other_client_past_a_round`, `a_burst_of_a_sandboxs_programs_is_taken_over_several_rounds`
  and `programs_connected_as_their_sandbox_ends_are_served`.
- **A waker dropped wakes nobody**, the last one too, and its source stays until it is removed. A part of Yuna that never calls its waker
  then costs no wake at the start, and no copy of the waker is kept for that. calloop ended the source, and woke the loop to do it. Refused: the
  same, since only a channel's reader has to know that nobody is left; it is told `Closed`. Checked by
  `the_last_waker_dropped_wakes_nobody`.
- **There is one clock type, `yuna-clock`'s.** The loop's timers are held by one, on real time. Yuna's own gives each round its next deadline
  while it is real; moved by hand, it gives none, since the call that moves it runs what came due. Limits that protect from a stuck program stay on real time when Yuna's clock is moved by hand.
- **epoll, and one timer for all.** Refused: io_uring, until a measure shows that epoll costs a budget; a timeout given to the wait itself, which
  counts whole milliseconds, or in its newer form lets the kernel wake late by 50 µs or more.

This page takes the place of [ADR-0096](../adr/0096-a-rest-auditor-naming-what-wakes-yuna-or-makes-it-draw.md). When a frame is drawn is in
[ADR-0118](../adr/0118-frames-presentation-times-and-the-clock.md); the threads, in
[ADR-0152](../adr/0152-the-table-of-tasks-one-spawner-the-x11-manager-inline-at-m2-17.md).
