- A program started by `spawn` has a bound on its memory: `max_memory_mb`, 4096 by default, or half
  the machine's memory if that is less, 0 for none. Where the user's systemd gives a control group,
  the program and all it started count together, and past the bound they alone are ended; elsewhere
  each process is bound alone. `memory` says which, and whether the bound was reached.
