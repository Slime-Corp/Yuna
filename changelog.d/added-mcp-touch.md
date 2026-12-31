- `yuna mcp`'s `touch` puts fingers on a seat's touchscreen, moves them and lifts them, one or up to 16 at once,
  as a tap, a swipe or a pinch does; programs read them by `wl_touch`. A seat has a touchscreen only if asked:
  `touch: true` at `seat create`, or `--touch` beside `yuna --headless --agent-seat`, whose scripts then use
  `yuna msg call touch`. `frames` gives these inputs the kind `touch`.
