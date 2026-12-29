# How Yuna reads and writes Wayland's messages

Concerns: `crates/yuna-wayland/src/wire`, `crates/yuna-wayland/tests`, `references/wayland`, `fuzz/targets/wire.rs`

The server's side, in `yuna_wayland::wire`, whose documentation gives its use. No program of Yuna's uses it before
[the switch](independence.md#the-proof).

- **Each fault gives its client libwayland's answer**: the same code on the same object, found in the same order, so that a
  message with two faults says the same one. The words are Yuna's own. Checked by
  `each_faulty_message_has_libwaylands_answer`, and by random sessions beside libwayland.
- **A request that makes two objects of one number is refused**, the one message that Yuna refuses and libwayland lets pass:
  it puts the second in the place of the first. No request of the published protocols makes two objects.
- **An error that the compositor finds ends its client at once.** While a request is handled, libwayland does the same; between
  two rounds, it waits for one more request of that client and has it handled: nothing can rely on it.
- **A round reads a client's socket once, 4,096 bytes at most**, then the others have their turn. libwayland reads until its
  buffer is full, 4,096 bytes too unless the compositor asks for more.
- **The last requests of a client that left are handled**, up to its last whole message: they were sent. libwayland forgets
  them when the socket's end is seen with them. A client that shuts its reading side alone ends the same way, at the first
  event that it cannot be told: Yuna shuts the other.
- **A client is never kept that cannot be told**: a socket that fails, or no descriptor left for its message, ends it, gives
  the compositor the reason, and tells no protocol error, since it did nothing wrong. The program raises its limit
  of open files at its start, so that one client's 1,024 descriptors do not take the others'.
- **A client may leave 1 MiB of events unread, then it ends**: the limit is given by the compositor, the memory comes as it is
  needed, never past that limit, and is given back once the client reads. A full socket is watched until it drains, never polled.
- **An event is of 4,096 bytes at most, and carries 28 descriptors at most**: whatever makes one cuts it. libwayland's server
  sends longer ones if its buffer is enlarged, and its own client then refuses them.
- **A number that is free again wakes no client by itself**: it goes with its next event, as with libwayland. Sent at
  once, it would wake each client one more time for an object that it ended itself.
- **The objects of a client are bounded by their numbers alone**, 15.7 million, as in libwayland. A lower limit would be a
  rule of the compositor's, which knows what its objects cost, and could end an honest client.
- **The memory of a request's arguments serves for the next**, so that a client that talks costs no allocation. Refused: a new
  row of arguments for each request, long enough for any. It was written first, and its copies cost nearly four times the
  instructions of the whole.

## Not built yet

- **The generator from the protocols' XML, the listening socket, `wl_fixes` and a trace of the messages**: the trial's second
  milestone brings them ([the plan](../plan/m2.25-waylands-wire.md)). Until then the interfaces are written by hand: the wire's own three, and those of the tests and the measure.
