# Captures, and what they hide

Concerns: `crates/yuna-core/src/drawing/capture.rs`, `crates/yuna-core/src/drawing/captures_out.rs`, `crates/yuna-core/src/drawing/capture_task.rs`, `crates/yuna-core/src/drawing/at_pointer.rs`,
`crates/yuna-core/src/drawing/named_cursors.rs`, `crates/yuna-core/src/screencopy.rs`, `crates/yuna-core/src/wlr_screencopy.rs`, `crates/yuna-mcp/src/captures.rs`,
`crates/yuna-scene/src/latch.rs`, `crates/yuna-scene/src/view.rs`

## When and how

- **A capture shows a frame that was drawn anyway**: the one its output is about to draw, or else the last. At rest, a
  recorder's next copy waits for a change, and costs nothing.
- **What shows at the pointer, a cursor or a drag's icon, is drawn for the capture that asks it**, into a small image that its
  copy lays over the output's. A moving pointer costs no frame, and is news to such a capture alone. Refused: in the output's image,
  which others need without it.
- **That capture comes at the refresh and counts as no frame, as does a client's at rest (owner)**: no program's is later for it.
  Refused: at once, as a frame, which put the program's off. Checked by
  `a_session_that_asks_cursors_delays_no_frame` and `a_copy_of_an_output_at_rest_delays_no_frame`.
- **A cursor that a program only names is the machine's theme's, else Yuna's arrow (owner)**. A thread reads it when
  a capture lacks it, which waits 250 ms at most. Animated, it wakes Yuna only while one waits. Refused: always the arrow.
- **No frame waits for a capture.** The GPU copies the image between its frame and the next; a task waits for the copy
  and writes it out. Refused: reading on the loop, which cost an agent's program 6 % of its frames; a second
  queue, which not every GPU has, kept for when a measure shows a frame lost.
- **Clients that ask the same part of one output in `wl_shm` share its copy**, one a refresh at most. A dmabuf
  has its own copy, written by the GPU.
- **A client's dmabuf is imported for its copy alone, and given to the GPU once no program uses it.** A driver may have every
  frame wait for what a program does in any buffer imported
  ([ADR-0210](../adr/0210-clients-dmabufs-with-vulkan-imported-while-shown-and-let-go-before-the-frame-that-no-longer-shows-them.md)).
  Refused: importing it when the client asks. Checked by `a_dmabuf_that_waits_is_not_imported` and `a_dmabuf_still_used_is_copied_into_once_it_is_not`.
- **A waiting capture keeps its memory**, 33 MB at 4K. Agents and clients have separate limits. A copy counts until it
  ends, even after its frame or session is destroyed. Refused: one buffer for all, held by the slowest reader.
- **Destroying the buffer fails the frame even at rest.** Checked by `a_destroyed_buffer_ends_the_wait_for_damage`.
- **A refused copy gives its client's buffer back at once.** Checked by
  `a_frame_refused_gives_its_buffer_back`.
- **A dmabuf that the GPU was told to write may be written though its copy then fails.** The client reads the buffer
  after a `ready` alone.

## What an agent gets

- **A PNG at the output's logical size**, unless it asks the physical or a smaller one: a pixel is then a unit of where it
  clicks. Refused: raw pixels or an uncompressed PNG, past what a model's API takes.
- **Its mapping, and an id that `pointer` takes.** Refused: the mapping alone, since a model that adds wrong clicks elsewhere
  without a word.
- **A window's capture is what is seen of it**, cut from its output, with whatever covers it: a click reaches what
  the picture shows. Refused: the window drawn alone, whose covered part would take the click of another. A hidden
  window is refused, with what shows it.

## What a client gets

- **Both protocols, for every client outside a sandbox, on its own seat's outputs.** `wlr-screencopy` stays while a tool of the
  owner's speaks it alone. Refused: agents' seats alone, where other projects' tests, which run `yuna --headless`, would
  lose them.
- **A failed or abandoned copy consumes no damage**: the next request has the same picture, even at rest. Checked by
  `only_a_delivered_picture_makes_the_next_copy_wait` and `a_frame_refused_leaves_its_picture_to_the_next`.
- **Each region has its own damage history.** Checked by `only_the_same_region_asked_again_waits` and
  `a_region_has_its_own_history_across_submissions`.

## What the scene hides from a capture

- **A window never captured is one black rectangle**, at full opacity and with square corners, in every capture and in any
  view rooted at it or above it; nothing below it is drawn, so a change in it damages nothing there. Refused: showing
  what is behind it, which leaves the user no sign of something hidden.
- **In a view of its own, a window is at opacity 1 with square corners**, as its application drew it; what it holds keeps
  its own. Else a shared window would darken while it fades, and have black corners. Checked by `a_view_rooted_at_a_window_leaves_out_its_fade_and_its_corners`.
- **The lock comes before every filter.** A capture of a locked session shows the lock, or black. Checked by
  `crates/yuna-scene/tests/scenes/lock.rs`.
- **The marks are on nodes, set by the core alone**: never captured, a cursor or a drag's icon, shown while locked. Refused: a
  second root for the lock in each view, which would carry the scene's state.
- **The core puts the lock's group and the cursors' directly under an output's root**, no other client's node in the lock's, and
  no drag's icon in the cursors' while the session is locked: all that lies there shows over a lock.
- **Only a view whose image stays on Yuna's own outputs may show a window never captured**: an output, or a picture in
  picture. A preview or a snapshot keeps its window's mark.

## Not built yet

- **Windows never captured, for the user**: Stage 2c, in every capture that Yuna serves, the portals included. A program that
  reads the display through the kernel sees them: the setting's documentation will say so
  ([ADR-0216](../adr/0216-a-window-never-captured-is-hidden-from-what-asks-yuna.md)).
- **A Wayland client's capture of one window**: Stage 2b, with `ext-foreign-toplevel-list-v1`. Whether it shows the window's
  popups is put to the owner then, and such a view gets its rate and its priority: until then a capture has no view.
- **A capture lowers its own rate rather than cost a game a frame, and says so**: Stage 4, measured beside a game.
- **Consent, asked before a client captures**: with the desktop, through the share picker.
- **HDR captures**: Stage 5.

From ADRs
[0121](../adr/0121-captures-what-is-seen-at-the-logical-size.md),
[0199](../adr/0199-captures-and-the-lock-in-the-scene-marks-a-filter-a-copy-and-the-roots-own-space.md),
[0216](../adr/0216-a-window-never-captured-is-hidden-from-what-asks-yuna.md) and
[0218](../adr/0218-a-captured-window-shows-neither-its-fade-nor-its-rounded-corners.md).
