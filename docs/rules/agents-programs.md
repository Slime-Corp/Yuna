# How an agent's programs are held

Concerns: `crates/yuna-process`, `crates/yuna-mcp/src/programs`, `crates/yuna-mcp/src/spawn.rs`, `crates/yuna-mcp/src/seats.rs`

`(owner)`: the owner decided it, and alone changes it. The bound on a program's memory is on
[another page](agents-tools.md#the-memory-of-a-program).

## Its home

- **A seat's programs share a throwaway home, never the user's (owner)**: `HOME` and the four XDG folders are in it, so that a
  program finds what another of its seat wrote. A variable named in `spawn`'s `env` wins: a test profile, or the user's own
  home on purpose. Refused: a home for each program, which would hide a launcher from what it starts. Checked by
  `a_seats_programs_share_a_throwaway_home_that_goes_with_the_seat`.
- **It is on disk, in `TMPDIR` or `/tmp`, not in the runtime folder (owner)**, a small file system in memory that the user's session
  needs. Nothing but the disk bounds it. It goes with its seat.
- **A folder of Yuna's is locked on itself from its `mkdir` on, and the sweep removes each one that no living Yuna holds (owner).**
  Refused: going by the pid in its name, which another process may have. A link is never followed, and another user's
  folder is left. Checked by `folders_no_living_yuna_holds_are_swept_and_held_ones_kept`.

## Its init

- **A seat has its own user, PID and mount namespaces, made at its first `spawn`, under one init, `yuna-init` (owner).** The programs
  of a seat see one another; Yuna, Xwayland and the buses' daemons stay outside. Refused: a namespace for each program, where
  `gdb` or a `wineserver` could not reach a sibling; a control group instead, which kills nothing once Yuna is killed;
  bubblewrap, which hides a program's exit status.
- **What programs lose there is accepted (owner)**: `sudo` does not elevate, nor does an AppImage mount through `fusermount3`.
- **Where the kernel refuses the namespaces, the same tree runs without them, and the seat says so** (`containment`). There an init killed
  at the same moment as Yuna leaves its programs, and `kill -9 -1` reaches the user's session. Every test of containment runs in
  both.
- **Whatever ends Yuna ends its seats.** The init's parent-death signal follows the *thread* that started it: Yuna starts every
  process from its state thread. Checked by `a_yuna_killed_by_sigkill_leaves_nothing_of_its_seats` and
  `a_yuna_whose_group_is_killed_as_codex_does_leaves_nothing_of_its_seats`.
- **`yuna-init` is a program apart, beside Yuna's own, of the same build (owner).** Another build is refused at its first word, so that
  their protocol is nobody else's contract. Refused: a hidden subcommand of `yuna`, which each seat would execute whole.
- **Nothing that Yuna starts keeps its ambient capabilities**: the session's Yuna may hold one that a program must not have.

## Its tree

- **A program is its guardian's whole tree**, a double fork with `setsid` included: `stop`, `freeze`, `thaw` and `slow` reach all of it,
  and it counts among the programs running until all of it has ended. Refused: its process group, which a program leaves at will.
- **A process belongs to a seat by its init, to a program by its guardian, never by its environment**, which a program changes.
  A client is named once, in the round that accepted it: its pid may be another's later. While a program starts, a client under the init
  that no guardian explains is that program's.

## What is asked of an init

- **Yuna never waits for an init, nor for systemd (owner).** A request is sent, and its answer read in the loop when it comes. While
  a `spawn` call waits for it, the seat's windows are served and the calls that already waited are answered in their time.
  Checked by `an_init_that_stops_answering_fails_the_call_made_of_it_alone`.
- **The calls that come after one that waits are held back until it is done**: they may count on its program, as they did when it
  was answered at once. So one thing is asked at a time. Refused: answering them out of order.
- **A late answer fails its call alone, never its seat (owner).** The limits are 5 s for an init's start, twice if the kernel
  refuses the namespaces, 5 s for each answer, 1 s for systemd, on real time whatever the seat's clock. What the init does past
  them is undone: a program that starts is ended, a tree that freezes goes on. A thaw or a SIGTERM cannot be: the program is told
  as it is. Checked by `a_program_frozen_or_thawed_late_is_as_it_is_told`.
- **A seat's end asks, then forces.** SIGTERM and SIGCONT through the init, `END_GRACE`, the init's end, `KILL_WAIT`, then SIGKILL to
  what is left, without the init's help. No stage waits but in Yuna's own stop. Checked by
  `a_seat_whose_init_is_stopped_ends_whole`.

This page was written with M2.17.
