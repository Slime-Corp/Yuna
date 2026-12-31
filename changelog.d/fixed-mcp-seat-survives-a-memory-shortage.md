- A seat of `yuna mcp` lives through a moment when the kernel lacks the memory for one message to or
  from the seat's init; before, it ended with its programs. Yuna sends the message again for a few
  milliseconds, then refuses that one call, saying that the machine is short of memory: the program
  keeps the pace it had. A shortage that holds the init's answer back 5 s fails that call alone.
