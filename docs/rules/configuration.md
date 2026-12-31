# What the configuration promises

Concerns: `crates/map.toml`, `crates/yuna-ipc`

Nothing of this page is built: it is Stage 2b's, in a crate to come, `yuna-config`. What was decided before it, KDL 2.0, includes, variants and the theme file, is in
[ADR-0129](../adr/0129-configuration-in-kdl-its-includes-and-variants.md).

## Not built yet

- **At 2b the file is read once, as Yuna starts.** Changes applied live, variants and the theme file come at 2c.
- **No error leaves the owner without a session.** A file that cannot be read as KDL gives way to the last one that could, which Yuna keeps a copy of, else to its own
  defaults, which always hold a terminal, a way out and the change of console. What is wrong is told with its line and its column.
- **In a file that can be read, a wrong or unknown key is an error, and the rest holds**: that key takes its default, so that an older Yuna reads a newer file. A word misspelt and passed over in silence is what a user looks for
  longest.
- **An action has one name everywhere**: in the file, in `yuna msg` and in the events, that of `yuna-ipc`'s command. A test finds a command
  without one.
- **The locker is read at login, and the keeper holds it** ([the session](session.md#what-the-keeper-holds)): read again by a Yuna that comes back, it could be
  a program's that changed the file and killed Yuna.
- **Yuna reads the file and never writes it.**
- **`uwui-kdl` reads the text, Yuna the meaning**: a pure crate, text in, settings or errors out.
