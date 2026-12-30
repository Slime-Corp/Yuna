- `client_left`, in MCP's `events` and on the IPC socket, says why Yuna ended a client: `not_reading`, one that read nothing
  while more events waited for it than Yuna keeps, such as a frozen program that is typed to, and `too_much_waiting`, one
  whose virtual devices did too much while its keymap was read. Both were told `closed`, which now says that the client left
  by itself, or sent what is not Wayland. The socket's protocol revision is 3.
