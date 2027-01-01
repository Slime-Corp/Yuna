# The rules in force

One page for each topic: what a change must respect, why, and what was refused. A decision is written here and nowhere
else, but for one that waits for its [milestone](../plan/README.md); Git keeps what a page said before.

```sh
scripts/rules.py <path>...   # the pages that concern these files: read them before changing the files
scripts/rules.py             # checks the pages; scripts/check.sh runs it
```

The pages so far: [the checks](checks.md), [CI](ci.md), [the test machine](test-machine.md), [the agents' tools](agents-tools.md), [how their programs are
held](agents-programs.md), [what Yuna writes
itself](independence.md), [the core and what is built around it](core.md), [captures](captures.md), [what a Wayland client gets of them](captures-for-clients.md), [the buffers that clients share](clients-dmabufs.md), [explicit synchronisation](explicit-synchronisation.md), [what shows an output's frames](outputs.md), [how Yuna asks the kernel to show something](the-kernels-display.md), [how it drives the monitors](driving-monitors.md), [which monitors are lit](monitors-as-outputs.md), [what clients know of the outputs](what-clients-know-of-outputs.md), [frames that fail and the GPU's
loss](frames-that-fail.md), [Wayland's messages](waylands-wire.md) and [their
types](wayland-protocols-code.md), [protocol modules and `yuna-wayland`](protocol-modules.md), [layer
shell](layer-shell.md), [the session lock](session-lock.md), [what activates a window](activation.md), [a surface's scale and its viewport](viewports-and-scales.md), [the colours that programs declare](colours-declared.md), [what a sandboxed program sees](sandboxes.md), [what one client may take of what all share](a-clients-share.md), [the seat](seat.md), [where X11 windows stack](x11-stacking.md), [when an Xwayland is ended](when-an-xwayland-is-ended.md), [the touchscreen](touch.md), [what programs say of their windows](xdg-shell.md), [a window's menus](popups.md), [the keyboards and the chain of inputs](keyboards.md), [the layout by default](layouts.md), [what a program is told of
accessibility](accessibility.md), [what wakes Yuna](event-loop.md), [how it holds its session](session.md), not built yet, and [what its
configuration promises](configuration.md). For any other topic, the [older
records of decisions](../adr/README.md#topics-without-a-page), the ADRs, still rule: that table names them. The
milestone that touches a topic writes its page from them, then takes its row out of the table; where the page covers a
part of the topic, the row stays, less that part. They are never all written at once: the milestones to come change the
core that most of them describe.

## Changing a rule

- **The page changes in the commit that changes the rule**, the new one in the place of the old one. The commit's message
  says what changed, and why.
- **`(owner)` after a rule** means that the owner decided it, and alone changes it. Another may be changed with a reason,
  told in the report or the pull request.
- **A rule read in an ADR carries no `(owner)`.** The owner decided those on what Yuna does and how it looks, on its
  architecture, formats, platforms and dependencies, on security and on privacy: ask before changing one.
- **A decision whose topic has no page yet** starts the page. One taken for a milestone that has not begun is written in
  that milestone's file instead; once it begins, the milestone writes the page.
- **Two rules that contradict each other**: the later is right when that is plain; else ask the owner.
- **A rule that a type, a test, a lint or CI comes to hold** leaves the page, unless its reason must be kept.

## Writing a page

```markdown
# When the compositor draws

Concerns: `crates/yuna-core/src/drawing/frames.rs`, `crates/yuna-scene`

- **A hidden window gets no frame.** Why, in a sentence. Refused: what someone would try again, and why not. Checked by
  `a_test_of_that_name`.

## Not built yet

- **What is decided and does not exist.** What brings it, and what holds until then.
```

- A rule is what a change must respect, and what a newcomer would undo: one to four sentences.
- Left out: how the code does it, a contract or a figure that the code's documentation states, history.
- A page answers one question, in under 1,000 words. Past that, it is cut in two.
- A page written without its rules being checked against the code says so.
- The check refuses a page of another form, and a rule in force that cites a path that the repository no longer holds, or
  a name of the code that it can tell from a plain word (`has_room`, `Surface::rate`). It cannot tell that a rule is
  true: the review does.
