# How Yuna asks the kernel to show something

Concerns: `crates/yuna-kms`, `references/kms`

DRM is the part of the kernel through which a graphics card's driver answers; KMS, the part of DRM that drives monitors. Yuna calls both
itself, without libdrm ([the rule](independence.md#the-boundary)). What the kernel's objects are is in the documentation of `yuna-kms`.

- **Every structure and number is written by hand, and compared with C's.** `references/kms` has the compiler say the size of each
  structure, the place and the size of each field, and each number, from the kernel's headers and from libdrm's copy of them. A
  name that a header lacks does not compile. Refused: code made from the headers by a tool, which brings all of them and a tool to keep.
  Checked by `every_structure_and_number_is_the_kernels` and `every_structure_and_number_is_libdrms`.
- **The calls are behind one trait, `Kernel`, in types of Yuna's own**: no address, no count, no structure of the kernel's but a mode's. So
  what decides is tested on a played kernel, and the `unsafe` code is in one file, `crates/yuna-kms/src/card.rs`.
- **Atomic only.** A change of the display is one `Request`, taken whole or refused whole. Refused: the older calls for a driver without it,
  a second path for hardware that nobody here has.
- **A commit asks for a flip's event by its token, and may do without**: the kernel refuses an event for a CRTC that is off and stays so, or for a
  request that changes none, where a test of the same request passes. The token is the whole request's: one that sets a screen that stays dark beside others
  asks none, or leaves that screen out. Without a token, nothing says when the commit is done, and the next one of the same planes or connectors may be
  refused by `EBUSY` (seen). Checked in the test machine.
- **A call that is cut short is made again as it was given**: the kernel writes its counts into the structure even then. That, an array that grew meanwhile,
  and events without end are tried a hundred times at most: a kernel that never settles gives an error, or waits for the next call, not a loop.
- **The crate opens no device and keeps no state**: whoever holds the session opens it, and gives the file. A file that is no display device's is
  refused before the first call, whose number would mean something else there.
- **The calls meet a real kernel in [the test machine](test-machine.md) alone**, where `crates/yuna-kms/examples/describe.rs` reads the played screens, turns
  one off and lights it again. Opening a display device that nobody holds takes it: never elsewhere.

This page was written with M2.31, under way: [its file](../plan/m2.31-the-kernels-display.md) says what comes.
