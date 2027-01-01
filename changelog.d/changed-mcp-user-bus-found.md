- `yuna mcp` looks for the user's session bus at `bus` in `XDG_RUNTIME_DIR` when `DBUS_SESSION_BUS_ADDRESS` is empty,
  as when it is unset; it tries each address of a list, abstract sockets among them, and refuses a malformed list whole.
