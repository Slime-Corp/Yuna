# What Yuna writes itself, and what proves it

Concerns: `Cargo.toml`, `deny.toml`, `crates/map.toml`, `crates/yuna/Cargo.toml`, `crates/yuna-render/Cargo.toml`, `crates/yuna-mcp/src/dbus`,
`crates/yuna-xwm`, `crates/yuna-input`, `crates/yuna-cursor`, `crates/yuna-core/src/rest.rs`, `references`

Which parts of a compositor Yuna writes, which it takes from uwui or keeps for good, and what a part of its own must prove
before it takes a library's place. The owner's choice of 2026-12-29: independence, with the highest bar, as for
[uwui](https://github.com/Slime-Corp/uwui/blob/e847461a43a05ef8ee6fc861d3714ae85437d843/docs/rules/independence.md). The order and the sizes are in
[the plan](../plan/README.md#what-yuna-writes-itself-and-when).

A *part* is what one library does today. A *wire* is a protocol's messages as bytes: their reading, their writing, the
objects that they name.

- **A library stays until its part has proved itself, whatever the date.** Nothing below forbids a library in use today, nor
  its new versions. No milestone under way waits for a replacement (owner).
- **The references are apart, in `references/`**: a project for each part, with its own `Cargo.lock`, as `fuzz/` is, so that
  neither a program nor Yuna's own lock holds them. The step `references` of the check gives a part and its judge the same bytes.
- **D-Bus is `uwui-dbus`; zbus is no direct dependency of Yuna's.** `uwui-dbus` still takes its `wire` module, the
  encoding, until uwui writes its own. `references/dbus` gives Yuna's former client and uwui's the
  same messages, right and faulty.
- **X11's wire is `uwui-x11`**, judged beside x11rb in uwui's repository, on real Xwaylands. A request that Yuna's manager
  newly makes is added there first. Refused: a second judge here.
- **How Yuna's messages work, and where they differ from libwayland on purpose**, has [its page](waylands-wire.md).

## Not built yet

### The boundary

- **Yuna writes what makes a compositor (owner):**
  - *Wayland's wire*, the server's side, and the code generated from the protocols' XML;
  - *the event loop*: its wakes, each named by its source, and its timers;
  - *the display*: the calls to the kernel's DRM and KMS, and the reading of a monitor's EDID;
  - *the session*, asked of logind over D-Bus;
  - *small parts*: cursor themes, the hash of its own ids, the pixel formats' codes; the wire of input emulation when it comes.
- **It takes from uwui (owner)** D-Bus, JSON, the log, images, the names of Vulkan's functions, the reader of KDL, and the
  text and icons of what uwui draws in Yuna. Until uwui has one, the library in use stays.
- **It keeps for good (owner):**
  - *the system's libraries*: libinput and libudev, libgbm, Vulkan's loader and the drivers, Xwayland, PipeWire, the encoders of
    video. Yuna writes the binding of those that it calls, and libxkbcommon's;
  - *`rustix`*, where uwui keeps `libc`. Yuna calls 69 of its functions: each would become an `unsafe` call of ours, for no
    gain known;
  - *the files of standards*: the XML of Wayland's and X11's protocols, `vk.xml`, xkeyboard-config.
- **It keeps libxkbcommon (owner)**, looked at again once the desktop is in daily use. Applications read a keymap with it: any
  difference types a wrong letter. jay's own is some 24,000 lines, and six of its reports are suspected to come from it.
- **libgbm stays because newer Intel GPUs seem to need it**: in Mesa's source, their driver gives a buffer the right to be shown
  only when libgbm, or a private structure, asks for it. Read, not run. gamescope does without libgbm, by that structure.
- **What enters no shipped program stays free**: proptest, WLCS, the references below, and the clients of the tests and the
  bench, on `wayland-client` and x11rb, so that no fault of Yuna's is on both sides of a test.

Refused by the owner: keymaps and system calls written too, some 10 to 20 milestones more; and the wire kept until a measure
shows that it costs a budget, which [ADR-0040](../adr/0040-the-wire-protocol-stays-wayland-rs.md) had chosen.

### The proof

[uwui's rule](https://github.com/Slime-Corp/uwui/blob/e847461a43a05ef8ee6fc861d3714ae85437d843/docs/rules/independence.md) holds: its conditions on official tests,
on the comparison, on figures and on hostile input; never two ways in the product; a trial of two milestones that gives the
cost; the stop at twice that cost, where the owner decides. What a compositor changes:

- **libwayland, in C, judges Wayland's wire (owner)**, never the library that is replaced, whose faults would pass for the
  rule. A message is compared byte for byte; a session by its meaning, since ids, serials and flushes may differ.
- **Faulty messages are sent on purpose (owner)**: of a wrong form, too long, cut short, out of range, without their descriptors,
  and floods. One client's fault ends that client alone; the others are served meanwhile.
- **Where no official test was found (owner)**, for an X11 client's wire, a loop, KMS or logind: the old library is compared,
  failures are simulated, and real applications run.
- **A week of agents' real use, on a trial build, comes before the switch (owner)**, in the place of screen readers. Then the
  library leaves the same day, and the way back is a revert. For what needs a screen, it is the owner's evening. Refused: both
  kept behind a switch during the week. Two enter `main` before their week, which agents then spend on them: the event loop, as
  the owner chose on 2026-12-30, two milestones waiting; X11's wire (owner, 2026-12-31), once Yuna's X11 tests pass on it.
- **The figures** are Yuna's [budgets](../budgets.md) and the parity script's, on the high tier, on the laptop and on the
  processor alone.
- **A replaced library stays as a reference** in `references/`, beside the judge. The clients of the tests and the bench are
  the exception, above.
- **A part estimated at two milestones or fewer is its own trial**: it stops at twice its estimate.

### Shared parts

- **A part that uwui uses too is born in uwui's repository (owner)**, under MIT OR Apache-2.0, in a crate that depends on
  nothing else there. The first project that needs it writes it; the other takes it by an exact commit.
- **Whoever read jay's code for a part does not write that part**: jay is under GPL-3.0-only.
