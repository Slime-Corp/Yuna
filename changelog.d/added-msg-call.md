- The IPC socket of an agent's seat calls every tool of `yuna mcp`: the request `call`, with a
  `tool` and its `arguments`, answers with the result MCP gives, a capture's image beside it.
  `yuna msg call TOOL [ACTION] [--ARGUMENT VALUE]... [-- COMMAND...]` asks it, and `capture --to
  FILE` writes the image. On the owner's seat every call is refused, `agent_seat_only`.
- Each seat of `yuna mcp` has an IPC socket of its own, `yuna_socket` in what `seat create` and
  `seat list` give, on which `yuna msg` reaches that seat alone; its subscribers are told
  `program_exited` too. `yuna --headless --agent-seat` starts programs with `yuna msg call spawn`,
  and ends them when it stops.
- `yuna msg --help` lists every kind of request the socket reads and every tool; `yuna msg call
  TOOL --help` gives a tool's arguments. A usage error of `yuna msg` is one line, no more the
  whole help.
