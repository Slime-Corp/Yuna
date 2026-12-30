- The pointer, the keyboard, the menus' grabs, the drags and the clients' virtual devices follow Yuna's own rules, no longer
  Smithay's. What programs may see of it:
  - a button that two devices hold is released by the last that lets it go, and only the client told of a press is told
    of its release;
  - a drag may start from a menu, never from a button already let go; it ends as soon as its source or its surface goes,
    and a refused one is told `cancelled`;
  - a second drag asked while one goes on is refused;
  - a menu that asks for a grab over one that has none is an error, as `xdg-shell` says; so are a cursor shape that does not
    exist and a touch device, which a seat never has;
  - a menu whose grab names its parent menu's serial is accepted;
  - a virtual keyboard with a keymap of its own keeps its modifiers and its group to itself, and the agent's keys keep
    theirs; the clients are told the keymap at each change of keyboard;
  - a virtual pointer's events reach the clients at its `frame`, and a client has 8 virtual devices at most.
- A client's keymap is read by `yuna-keymap`, an executable installed beside `yuna`, bounded in size and time.
- The seat's keymap is XKB's default rules and model with the layout asked: the variables `XKB_DEFAULT_RULES` and
  `XKB_DEFAULT_MODEL` are no longer read.
