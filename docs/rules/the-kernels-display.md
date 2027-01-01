# How Yuna asks the kernel to show something

Concerns: `crates/yuna-kms/src/card.rs`, `crates/yuna-kms/src/kernel.rs`, `crates/yuna-kms/src/uapi.rs`, `crates/yuna-kms/src/edid.rs`, `crates/yuna-kms/src/library.rs`, `crates/yuna-kms/src/buffers.rs`, `crates/yuna-kms/src/hotplugs.rs`, `references/kms`, `fuzz/targets/edid.rs`

DRM is the part of the kernel through which a graphics card's driver answers; KMS, the part of DRM that drives monitors. Yuna calls both
itself, without libdrm ([the rule](independence.md#the-boundary)). What it asks of them for a monitor is in [a page of its own](driving-monitors.md). What the kernel's objects are is in the documentation of `yuna-kms`.

- **Every structure and number is written by hand, and compared with C's.** `references/kms` has the compiler say the size of each
  structure, the place and the size of each field, and each number, from the kernel's headers and from libdrm's copy of them. A
  name that a header lacks does not compile. Refused: code made from the headers by a tool, which brings all of them and a tool to keep.
  Checked by `every_structure_and_number_is_the_kernels` and `every_structure_and_number_is_libdrms`.
- **The calls are behind one trait, `Kernel`, in types of Yuna's own**: no address, no count, no structure of the kernel's but a mode's. So
  what decides is tested on a played kernel, and the `unsafe` code of the calls is in one file, `crates/yuna-kms/src/card.rs`.
- **Atomic only.** A change of the display is one `Request`, taken whole or refused whole. Refused: the older calls for a driver without it,
  a second path for hardware that nobody here has.
- **The oldest kernel is 6.8**, the first with `CLOSEFB`, by which a framebuffer goes [without turning off what still shows it](session.md): read in the kernel's headers, never run.
  The colour pipeline, of 6.19, is asked for and done without.
- **A commit asks for a flip's event by its token, and may do without**: the kernel refuses an event for a CRTC that is off and stays so, or for a
  request that changes none, where a test of the same request passes. The token is the whole request's: one that sets a screen that stays dark beside others
  asks none, or leaves that screen out. Without a token, nothing says when the commit is done, and the next one of the same planes or connectors may be
  refused by `EBUSY` (seen). Checked in the test machine.
- **A call that is cut short is made again as it was given**: the kernel writes its counts into the structure even then. That, an array that grew meanwhile,
  and events without end are tried a hundred times at most: a kernel that never settles gives an error, or waits for the next call, not a loop.
- **The crate opens no device, and its calls keep no state**: whoever holds the session opens it, and gives the file. A file that is no display device's is
  refused before the first call, whose number would mean something else there.
- **Of a monitor's EDID, the block of data that it gives the card, Yuna reads who it is and no more**: its maker, its model, as a name and as a number, and its serial
  number. Its modes and its size are the kernel's to read, which knows the faults of many monitors. An EDID whose first block is cut short or has a wrong sum gives no
  identity rather than half of one: two monitors would share it. Checked by `crates/yuna-kms/tests/edid`, and by the fuzz target `edid`.
- **A maker is told by its three letters**, as the EDID has them: `GSM`, not LG. Refused: the table of the makers' names, thousands of lines to
  keep for a name that a configuration need not hold.
- **The identity is the one that libdisplay-info reads**, but for the blanks around a text, which Yuna takes off. Checked by
  `references/kms/tests/monitors.rs` on that library's real EDIDs, damaged ones and random ones.
- **Two of the system's libraries are kept, libgbm and libudev** ([why](independence.md#the-boundary)), by bindings of Yuna's own. The C compiler checks the type of each
  function against the library's header as `references/kms` is built: one that differs does not compile. Of a buffer's handle, a union, only the size is: Mesa
  writes its number alone, the one half that is read. Refused: the crates that bind them, for 23 functions.
- **They are loaded when a real screen is opened (owner)**, by `libloading`, not when Yuna starts: a Yuna without a screen, an agent's or CI's, holds neither and starts where they
  are missing. One that is not found refuses the screen, and is named. Checked by `a_library_that_is_missing_is_named`.
- **The buffers are made on the card's render node**, never on the display's file, which [outlives a crash](session.md) with whatever libgbm left in it. A card without one,
  VKMS, has its display device opened anew, by a file that gives the display up at once: the kernel gives it to whoever opens the device while nobody has it. They are black from the start: a card may give memory that holds what was there before.
- **A monitor plugged in is heard of by udev's event of that card**, not the kernel's own: by then the system has done with the device. What is told may be old, so
  the connectors are read again, and only they say what changed; so are they when events were lost. Where no `udevd` runs, nothing is told.
- **The calls meet a real kernel in [the test machine](test-machine.md) alone**, where `crates/yuna-kms/examples/describe.rs` reads the played screens, turns
  one off and lights it again, and `crates/yuna-kms/examples/screens.rs` has `Display` drive them. Opening a display device that nobody holds takes it: never elsewhere.

This page was written with M2.31, which [waits for its run on real monitors](../plan/m2.31-the-kernels-display.md): no real card has been asked yet.
