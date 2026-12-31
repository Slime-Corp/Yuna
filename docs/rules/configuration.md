# What the configuration promises

Concerns: `crates/map.toml`, `crates/yuna-ipc`, `docs/example.kdl`

Nothing of this page is built: it is Stage 2b's, in a crate to come, `yuna-config`. What was decided before it, KDL 2.0, includes, variants and the theme file, is in
[ADR-0129](../adr/0129-configuration-in-kdl-its-includes-and-variants.md). [`example.kdl`](../example.kdl) is the file whose words the owner
agreed to on 2026-12-31: it says how most things are written, and this page why.

## Not built yet

- **At 2b the file is read once, as Yuna starts.** Changes applied live, variants and the theme file come at 2c.
- **No error leaves the owner without a session.** A file that cannot be read as KDL gives way to the last one that could, which Yuna keeps a copy of, else to its own
  defaults, which always hold a terminal, a way out and the change of console. What is wrong is told with its line and its column.
- **In a file that can be read, a wrong or unknown setting is an error, and the rest holds**: that setting takes its default, so that an older Yuna reads a newer file. A word misspelt and passed over in silence is what a user looks for
  longest. **What is known and not built yet is neither**: it is read, a warning says so where errors are told, and it does nothing. A warning never makes
  `yuna --check-config` fail. So the example is read without an error from the
  first day.
- **An action has one name everywhere**: in the file, in `yuna msg` and in the events, that of `yuna-ipc`'s command. A test finds a command
  without one. The file writes it with dashes, `close-window`, as it writes every name; JSON keeps its underscores, `close_window`.
- **The locker is read at login, and the keeper holds it** ([the session](session.md#what-the-keeper-holds)): read again by a Yuna that comes back, it could be
  a program's that changed the file and killed Yuna.
- **Yuna reads the file and never writes it.**
- **`uwui-kdl` reads the text, Yuna the meaning**: a pure crate, text in, settings or errors out.

## How it is written

Not built yet either.

- **The file has the shape of niri's, and its actions the names of Yuna's commands (owner).** Whoever comes from niri finds the same blocks
  (`output`, `input`, `layout`, `binds`), and one word serves the file and the commands. Only the shape is taken, never niri's code nor its text. Refused: a line for
  each key without braces, as uwui's tables of shortcuts have it; niri's names for the actions too, which would rename Yuna's commands
  and speak of columns where dwindle has none.
- **A key does one action.** A second one between its braces is an error, not passed over.
- **Held, a key repeats only what is done by steps (owner)**: the actions that begin with `focus`, `move` or `change`. The rest needs `repeat=#true`, as the volume; `cycle-width` and the toggles are of the rest.
  `repeat=#false` stops a step, as for `move-window-to-special`, which leaves the view where it is: each repeat would take another window. Refused: all
  repeats, as in niri, where a key held a moment too long opens 25 terminals a second and a toggle ends either way.
- **The `binds` block takes the place of Yuna's own keys, whole**: what a file binds is all that is bound. A file without the block keeps them, and with them
  [a terminal and a way out](#not-built-yet). **A line in error binds nothing**, the error names its key, and the others hold; Yuna's own key does not come
  back in its place. A block that binds nothing at all counts as no block. Refused: the two mixed, where a key removed from the file would still act.
- **A key works on the lock screen only if it says `allow-when-locked=#true`.**
- **A key is named by what it types without Shift, else by its place on a US keyboard**: on a French AZERTY no key types a digit without Shift, and a Cyrillic layout has no
  Latin letter. What a key types wins over a place, by the first layout of the list. Two lines that fall on one key are an error, told with both.
- **Sizes act in both tilings (owner)**: `change-width` widens a column, or moves dwindle's split, so that one key serves both. Refused: an action for each tiling, and
  two sets of keys.
- **A workspace is named by a text**, `"1"`: a number would read as its place in the list.
- **The change of console is not a binding**: no file can take away a way out.
- **`wrap=#true` acts in scrolling columns alone**: along the strip, or inside a column. In dwindle and among floating windows, where no window is the last, the
  focus stops at the output's edge as without it.
- **`tiling` sets the desktop's own default.** The example asks for columns; without it a workspace tiles in dwindle
  ([layouts](layouts.md)).
- **The example names only programs that this repository names already or that anyone can install**: it is public. The owner's own file has more of them.
