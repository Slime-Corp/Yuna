# What the configuration promises

Concerns: `crates/map.toml`, `crates/yuna-config`, `crates/yuna-ipc`, `crates/yuna-socket/src/configuration.rs`, `crates/yuna/src/configuration.rs`, `docs/configuration.md`, `docs/example.kdl`

[`example.kdl`](../example.kdl) is the file whose words the owner agreed to on 2026-12-31; [the reference](../configuration.md), written from the
code's own tables, gives every setting. What was decided before, KDL 2.0, includes, variants and the theme file, is in
[ADR-0129](../adr/0129-configuration-in-kdl-its-includes-and-variants.md).

- **No error leaves the owner without a session.** A file missing, damaged, empty or past `MAX_TEXT` gives way to the copy of the last one that
  could be read, else to Yuna's defaults, which hold a terminal and a way out. An empty file counts as damaged, as a full disk leaves it: a
  comment alone asks for the defaults. Checked by `a_file_that_cannot_be_read_gives_the_last_one_that_could`.
- **In a file that can be read, a wrong or unknown setting is an error, and the rest holds**: it takes its default, so that an older Yuna reads a newer file. A
  word misspelt and passed over in silence is what a user looks for longest. **What is known and not built yet is a warning**, and never makes `yuna --check-config` fail.
- **Yuna reads the file, never writes it**, and copies the user's own alone, under its whole path: another profile, or a file
  named on the command line, would else take its place.
- **Headless, a file is read only when `--config` asks**, and never for an agent's seat: a test never depends on its user's files.
- **`uwui-kdl` reads the text, `yuna-config` the meaning, `yuna` the disk.** One set of tables drives the reader, the fix told with an error and the reference:
  a setting is added there alone, with the milestone that it waits for.
- **A file is right or wrong whatever the monitor**: a spring over 1.5 s is refused by its time across the largest output there can be.
- **An action has one name everywhere**, that of `yuna-ipc`'s command: `close-window` in the file, `close_window` in JSON. Checked by
  `every_command_is_an_action_under_its_own_name`, which says why five commands have none.
- **No file holds Yuna's start**: past `MAX_ERRORS` an error is counted, and nothing is searched for it. Checked by `no_text_takes_long`.
- **Gaps stop at 200 pixels, and a fixed size starts at 100**, so that a slip of the hand is an error. A small share between wide gaps can still leave a sliver.
- **A file describes 100 monitors and names 100 workspaces at most, a seat keeps `MAX_WORKSPACES`**: each is compared whenever one may have changed, and an agent could add them without end.

## How it is written

- **The file has the shape of niri's, and its actions the names of Yuna's commands (owner).** Whoever comes from niri finds the same blocks, and one word serves the file and
  the commands. Only the shape is taken, never niri's code nor its text. Refused: a line for each key without braces; niri's names for the actions, which speak of columns
  where dwindle has none.
- **A key does one action.** A second one between its braces is an error.
- **Held, a key repeats only what is done by steps (owner)**: the actions that begin with `focus`, `move` or `change`. The rest needs `repeat=#true`, and
  `repeat=#false` stops a step, as for `move-window-to-special`: each repeat would take another window. Refused: all repeats, as in niri, where a key held a moment too long opens 25
  terminals a second.
- **The `binds` block takes the place of Yuna's own keys, whole.** A file without the block keeps them. **A line in error binds nothing**, and Yuna's own key does not come back in its
  place. A block that binds nothing at all counts as no block. Refused: the two mixed, where a key removed from the file would still act.
- **A setting or a key given twice is an error, and the first holds.**
- **A key works on the lock screen only if it says `allow-when-locked=#true`.**
- **A workspace is named by a text**, `"1"`: a number would read as its place in the list.
- **`tiling` sets the desktop's own default.** The example asks for columns; without it a workspace tiles in dwindle ([layouts](layouts.md)).
- **The example names only programs that this repository names already or that anyone can install**: it is public.

## Not built yet

- **The desktop reads the user's file as it starts**, by the same way as `--config`: M2.35. Changes applied live, variants and the theme file: 2c.
- **An error found at login shows as the shell's notification**: M2.39. Until then the log and `yuna msg configuration` tell it.
- **The change of console is no binding**, so that no file can take it away: M2.33.
- **A key is named by what it types without Shift, else by its place on a US keyboard**, M2.33: on a French AZERTY no key types a digit without Shift, and a Cyrillic layout has no Latin letter. What
  a key types wins over a place, by the first layout of the list. Two lines that fall on one key are an error, told with both.
- **Sizes act in both tilings (owner)** by one action: `change-width` widens a column, from M2.33, or moves dwindle's split, from M2.42. Refused: an action for each tiling.
- **`wrap=#true` acts in scrolling columns alone**, M2.33: along the strip, or inside a column. Elsewhere no window is the last, and the focus stops at the output's edge.
- **The locker is read at login, and the keeper holds it** ([the session](session.md#what-the-keeper-holds)), M2.38: read again by a Yuna that comes back, it could be a program's that changed
  the file and killed Yuna.
