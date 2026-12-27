- MCP's `pointer` `release`, on an X11 program that drags, waits for it to answer the pointer's last
  motion, 0.1 to 0.2 s as a rule and about 1 s at most: a drag pressed by one call and released by the next, given
  a place, drops there, where a hidden X11 window could take it.
