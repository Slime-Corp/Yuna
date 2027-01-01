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
- **A call that is cut short is made again, and an array that grew is asked again, a hundred times at most**: a monitor plugged in meanwhile
  changes the arrays, and a signal cuts a call. A kernel that never settles then gives an error, not a loop.
- **The crate opens no device and keeps no state**: whoever holds the session opens it, and gives the file.
- **The calls meet a real kernel in [the test machine](test-machine.md) alone**, where `crates/yuna-kms/examples/describe.rs` reads the played screens and
  lights one. Opening a display device that nobody holds takes it: never elsewhere.

This page was written with M2.31, under way: [its file](../plan/m2.31-the-kernels-display.md) says what comes.
