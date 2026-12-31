# How Yuna reads and writes Wayland's messages

Concerns: `crates/yuna-wayland/src/wire`, `crates/yuna-wayland/src/listening.rs`, `crates/yuna-wayland/tests`,
`references/wayland`, `fuzz/targets/wire.rs`, `fuzz/targets/requests.rs`

The server's side: the messages in `yuna_wayland::wire`, whose types have [their page](wayland-protocols-code.md), and the
socket where clients come in `yuna_wayland::listening`. Their documentation gives their use. No program of Yuna's uses them before
[the switch](independence.md#the-proof).

## The messages

- **Each fault gives its client libwayland's answer**: the same code on the same object, found in the same order, so that a
  message with two faults says the same one. The words are Yuna's own. Checked by
  `each_faulty_message_has_libwaylands_answer`, and by random sessions beside libwayland.
- **A request that makes two objects of one number is refused**. libwayland lets it pass:
  it puts the second in the place of the first. No request of the published protocols makes two objects.
- **An error that the compositor finds ends its client at once.** While a request is handled, libwayland does the same; between
  two rounds, it waits for one more request of that client and has it handled: nothing can rely on it.
- **A round reads a client's socket once, 4,096 bytes at most**, then the others have their turn. libwayland reads until its
  buffer is full, 4,096 bytes too unless the compositor asks for more. A read also stops at the first send that brings
  descriptors: a message whose descriptor comes in a later read than its last byte ends its client, where libwayland, which reads
  on, may have both. Its own clients send descriptors first. Checked by
  `a_descriptor_that_comes_after_its_message_is_too_late`.
- **The last requests of a client that left are handled**, up to its last whole message: they were sent. libwayland forgets
  them when the socket's end is seen with them. A client that shuts its reading side alone ends the same way, at the first
  event that it cannot be told: Yuna shuts the other.
- **A client is never kept that cannot be told**: a socket that fails, or no descriptor left for its message, ends it, gives
  the compositor the reason, and tells no protocol error, since it did nothing wrong. The program raises its limit
  of open files at its start, so that one client's descriptors, 1,024 each way at most, do not take the others'.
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

- **`wl_fixes` is the wire's own**, once the compositor offers it: a registry ends, and a global withdrawn is forgotten once
  every registry that heard of it has acknowledged it or ended. Few clients acknowledge: the compositor still forgets a global
  itself, after a time that it chooses, long enough for those that do: an acknowledgement of what is not gone, or no longer
  known, ends its client, as with libwayland.
- **The trace writes libwayland's lines**, those of `WAYLAND_DEBUG=server`, which whoever debugs a client knows. The
  characters of a client's text that command a terminal, or change the order in which a line is read, are escaped. The compositor turns it on while
  Yuna runs, and gives the lines their time and their place. Off, it costs one comparison a message.

## The socket where clients come

- **A name is held as libwayland holds it**, by a lock on a file beside the socket: neither takes a name that the other
  uses, and the socket of a program that died is taken again. What is not a socket is left there, and the next name taken.
- **The lock's file stays once Yuna has ended**, empty. libwayland takes its own away; but a libwayland that starts at that moment
  would lock a file without a name, and the next program would take its socket. Checked by
  `the_name_of_a_program_that_looks_once_is_never_taken`.
- **It reads no variable of the environment, starts no thread and polls nothing**: the caller gives the folder and watches the
  descriptor.
