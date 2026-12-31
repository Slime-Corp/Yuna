- A seat keeps 8,192 named workspaces at most: `add_workspace`, or a command that names a new one, is then refused, with the new
  reason `too_many_workspaces` on the socket, whose `most` is that bound. Remove one first.
