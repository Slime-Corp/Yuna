# Where the types of Wayland's messages come from

Concerns: `crates/yuna-wayland-generator`, `crates/yuna-wayland/src/protocol`, `crates/yuna-wayland/src/wire/typed.rs`,
`crates/yuna-wayland/tests/wire/typed.rs`, `references/wayland/tests/protocols.rs`

The requests, the events and the enumerations of each protocol that Yuna speaks on [its own wire](waylands-wire.md), a Rust
type each, in `yuna_wayland::protocol`.

- **A generator writes it from the official descriptions, and it is committed**: a build needs no XML, and a change is read in
  its diff. `cargo run -p yuna-wayland-generator` writes the files again; a test refuses that they differ from the
  descriptions of the shell, so that a new version of these is taken on purpose. Refused: written as Yuna builds, which every
  build and every package would pay for.
- **A protocol that the generator does not understand whole is refused**, with the place of the fault: an unknown element or
  attribute, a text where none belongs, a name that is nowhere, two names that are one in Rust. What `wayland-scanner` refuses is
  refused too. An official description says nothing by accident. Checked
  on the core protocol and all of `wayland-protocols`, though Yuna has the code of the core and `xdg-shell` alone: each other
  comes with the milestone that uses it, by a line in `official.rs`.
- **`wayland-scanner`, in C, judges it**: each message, its version, its arguments and each value of an enumeration are
  compared with the C code that it writes, and random sessions of every request and every event with libwayland.
- **A number that has a meaning stays a number in the request**, and `from_wire` gives its meaning for the object's version, or
  the number itself. The protocol names an error of its own for each wrong one: the module answers, as those of the
  [compositor's modules](../plan/m2.21-layer-shell-and-the-shape-of-a-module.md) do.
- **A text is bytes**: the protocol asks for UTF-8, libwayland checks nothing, and so neither does the wire.
- **A type costs a few instructions, and is taken**: some 50 more a request than a row of arguments that the compositor would
  tell apart itself. In exchange, a wrong argument does not compile.
- **The interfaces of a protocol are one table**, `INTERFACES`: they name each other, which only a global may do, and a global
  is listed in `crates/map.toml` with its reason.
