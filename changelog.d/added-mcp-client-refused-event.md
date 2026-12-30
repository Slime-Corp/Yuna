- `yuna mcp`'s `events` tells a seat's agent `client_refused` when the seat's socket closes
  connections past its bound of clients, with the bound and how many were refused since its last
  such event, at most once a second: refusals after the last told are told together, a second after
  it, on the seat's clock (ADR-0147). `rest` names that wake `clock_refusals`.
