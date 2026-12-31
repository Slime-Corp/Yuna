- `yuna --headless --config[=FILE]` starts on a configuration file in KDL 2.0: without FILE, `yuna/config.kdl` in
  `XDG_CONFIG_HOME`, else in `~/.config`. The layout, the animations, the cursor's theme and the named workspaces follow
  it; the monitors, the keyboard, the keys and the programs are read, and wait for the desktop. A setting unknown or wrong
  is an error told with its line and its column, and the rest holds; a file that cannot be read gives way to the
  last one that could, of which Yuna keeps a copy under `yuna/last-read` in `XDG_STATE_HOME`, else in `~/.local/state`,
  then to Yuna's own defaults. Every setting is in `docs/configuration.md`.
- `yuna --check-config[=FILE]` prints what is wrong in that file, with what to write instead, and starts nothing; it exits
  1 for an error, 0 for warnings alone.
- `yuna msg configuration`, and the socket's request `configuration`, tell which file a Yuna started on and what is wrong in it.
