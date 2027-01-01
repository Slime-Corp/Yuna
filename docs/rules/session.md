# How Yuna holds its session, and what brings it back

Concerns: `crates/map.toml`, `crates/yuna-core/src/tasks.rs`

The *session* is what logind gives a login: the right to the screen, the keyboards and the mice of a seat. The *keeper* is the small
program that holds it and starts Yuna. Of this page only [the display's calls](the-kernels-display.md) are built: the rest is
Stage 2b's, decided at its framing on 2026-12-31, in two crates to come, `yuna-session` and `yuna-keeper`. The kernel is read at 7.4 and systemd at 262, in their sources; nothing was run.

## Not built yet

What survives a failure is in [ADR-0080](../adr/0080-what-survives-a-failure-and-yunas-own-panics.md); this is how.

### What the keeper holds

- **The keeper alone speaks to logind for the session.** When the connection that took control closes, logind takes the display back and gives
  the console its text again: held by Yuna, each crash would show it. Refused: systemd's store of descriptors, which does not keep
  that connection. A logind that is killed finds its controller again; one that is restarted in order gives the console its text and forgets it: the keeper then asks for
  control and the devices again.
- **The display's descriptor outlives a Yuna; the rest does not.** While the keeper holds a copy, the kernel frees none of its framebuffers, and the
  last picture stays. So that file serves the display's calls alone: libgbm works on another, of Yuna's own, or each crash would leak a whole
  driver's memory until the log out. A handle is closed as soon as its framebuffer exists, a blob once it is committed: the kernel lists neither.
- **An old framebuffer goes after its own output's flip, by `CLOSEFB`**: `RMFB` turns off the plane that still shows it.
- **What a session rests on is read at login, and the keeper gives it to each next Yuna**: the build, held open; the graphics driver's real path,
  which a system's update moves; the locker's program, arguments and environment. Else an update would restart a session into what
  nobody tried, and a program that rewrites the configuration, then kills Yuna, would name its own locker.
- **The keeper never waits on a call, and stays small**: no renderer, no layout, no Wayland object. Its end ends the session, Yuna and its
  programs, and the login screen comes back.

### Crashes and hangs

- **A life under a minute counts as a failed one.** The third in a row starts plain (defaults, no shell, no plane but the first), the
  fifth ends the session. A login that never showed a frame is not tried again: its reason goes to the console. Refused: ten crashes in a minute, a rate
  that a start of some seconds never reaches.
- **A hang is found by a timer of the kernel's, which runs only while something is owed**: a start, a round of its loop that has begun, a frame, a commit, a pause, a sleep. Yuna and its
  display thread each write what they owe and a count in shared memory, and set the timer when none runs; when it rings, the keeper looks: nothing
  owed, it stays off; the count moved, it is set again; else Yuna is ended. At rest nothing wakes, and a fast mouse costs no call. Refused: a ping, which wakes
  both for ever; a timer around each round alone, blind to a lost wake.
- **There are two delays**, the long one while Yuna says that it is inside a call to the GPU's driver: a reset lasts 10 to 40 s, and ends no session.
- **A Yuna that a kill does not end in 10 s ends the session**: a second one never starts beside it. One that crashed is another case: it tells the keeper as it
  falls, runs no more code while the kernel dumps it, and is replaced at once.
- **The owner always has a way out that needs neither Yuna nor its keeper**: nothing inhibits the power key, and the NixOS module lets the kernel's
  own key take the keyboard back (`kernel.sysrq` with its keyboard bit).

### Pauses

- **A console switched, a sleep and a GPU's loss take one path**: nothing draws nor waits, then the outputs are probed and drawn whole.
- **logind takes the display before Yuna hears of it**, and waits for nobody where there are consoles: a commit refused with `EACCES` means paused,
  never a frame refused.
- **Sleep waits until no output shows the session**: locked, off or paused. A Yuna on another console answers at once.
- **Each start and each return sets the display's whole state**, every plane and property: another compositor leaves its own behind.
- **Yuna changes the console itself**, at Ctrl+Alt+F1 to F12, from the thread that reads the keyboard, through the keeper (logind asks polkit): logind mutes the kernel's for whoever controls
  the session, and a state thread that hangs would hold the owner.

### Who commands it, and what is beside it

- **The desktop's command socket is open to every program of the user outside a sandbox (owner)**, as every rival's. It gives commands, state
  and events, never an agent's tools (input, captures, accessibility). While locked it refuses what shows, moves or closes a window, and still tells the lock's
  state. Refused: a list of programs allowed, which any program of the user could run in its own place.
- **Yuna's programs live in units bound to a unit of its own, never to `graphical-session.target` alone**: a user's sessions share one systemd, and
  one's log out would end the other's. A login is refused while that target is active; a try beside another session, which says so on its command line, touches neither the target
  nor the shared environment.
- **The tests' session is played**, by a keeper of the tests that pauses, resumes, refuses and dies on demand; the real logind is met in the test
  machine, never on the owner's.
