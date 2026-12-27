- MCP's `pointer` `release`, on a program that may start a drag, waits for it to answer the
  pointer's last motion, 0.1 to 0.2 s as a rule and about 1 s at most: a drag pressed by one call and
  released by the next, given a place, drops there. An X11 program's could land in a hidden X11
  window, and a Wayland program's was never started.
