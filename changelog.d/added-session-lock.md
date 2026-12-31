- `ext-session-lock-v1` for every client outside a sandbox: a locker shows its surface on each output and
  alone has the keyboard and the pointer until it unlocks. From its request on, every output is black but for its surfaces, in
  captures too; a locker that dies leaves the seat locked, and a new one may take over. MCP's `capture` of
  a window and `accessibility` fail while a seat is locked, and say so.
