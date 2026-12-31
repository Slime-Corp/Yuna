# Explicit synchronisation

Concerns: `crates/yuna-core/src/explicit_sync.rs`, `crates/yuna-core/src/explicit_sync`, `crates/yuna-wayland/src/drm_syncobj.rs`

By default, the kernel tells when a client's buffer is drawn, by a fence that it keeps with the buffer, and `wl_buffer.release` tells the client that the
buffer is its own again. With `wp_linux_drm_syncobj_v1`, the client says both with points on timelines of its own: Yuna waits for the first and
reaches the second. NVIDIA's driver needs it, since its buffers may carry no fence.

- **A commit waits for its acquire point as for a fence**, in the same queue, with the same bounds and the same cases that let it go early
  ([ADR-0211](../adr/0211-a-commit-waits-in-its-queue-until-its-buffer-is-drawn.md)). The buffer's own fences are not looked at: the client answers for its point, and a
  fence of unrelated work would hold its image for nothing. Refused: handing the point to the GPU with Yuna's frame, which would hold every window for one client.
  That ADR sets no limit of time, since the kernel ends a drawing that hangs its GPU; nobody ends a point whose drawing was never given to one. Such a surface
  keeps its last image until its 33rd commit, and harms itself alone.
  Checked by `a_commit_waits_for_its_point_and_gives_the_buffer_before_back_by_another`.
- **A release point is reached once nobody holds the buffer**: neither a commit that waits, nor the surface that shows it, nor a frame that reads it. A commit that never
  shows reaches its own too, or its client would wait for ever. It is a value that its holders share, and whose end reaches the point, so that no case has to be thought of.
  A synchronised subsurface's image is given back as the next one replaces it, though its window has taken neither; one that a commit took is held until it goes from the
  screen, even if its surface was synchronised again meanwhile. In a subsurface of a synchronised subsurface, replaced images come
  back with the window's commit alone ([debt](../debt.md#the-headless-compositor)).
  Checked by `a_buffer_that_never_shows_is_given_back`, `a_synchronised_subsurfaces_replaced_images_come_back_at_once`,
  `an_image_queued_while_desynchronised_is_held_until_it_goes` and `a_late_frame_keeps_the_point_of_the_buffer_it_reads`.
- **Points that come after their buffer was taken are no error**: Smithay has a window's commit take what its synchronised subsurface attached and
  did not commit yet ([debt](../debt.md#the-headless-compositor)), so that the subsurface's own commit finds points and no buffer. Its client did nothing wrong: the points are taken for
  that buffer's. Not so yet once the subsurface is synchronised no more ([debt](../debt.md#the-headless-compositor)). So a client that gives points with no buffer there is not told. A frame that read the buffer before
  its points came does not hold them: they are lost sight of for that frame alone, until M2.16 takes only what is committed. Checked by `a_window_that_commits_before_its_subsurface_ends_no_client`.
- **Points are reached at the end of a round, once the renderer has let the buffer go**, as events are sent. Reached at once, the client could draw in a buffer still
  imported, and the next frame wait for it ([ADR-0210](../adr/0210-clients-dmabufs-with-vulkan-imported-while-shown-and-let-go-before-the-frame-that-no-longer-shows-them.md)).
- **Offered with `--gpu` alone**, where the kernel tells when a point is reached (Linux 6.6). Timelines are the kernel's, reached through a render node, and Yuna opens
  none when it draws on the processor. Clients of the processor's Yuna are waited for by their fences.
- **Yuna calls the kernel itself**, five calls in `timelines.rs`, the one module that knows them. Refused: a crate for DRM, of which they are all that this needs.
- **The tests keep the timelines in the kernel's place** (`TimelineDevice`): no test opens a GPU, and lavapipe has none to give. The kernel's are tried by hand, on a GPU: on 2026-12-31, on an RX 9070 XT, `vkcube` showed 200 images at 60 Hz on
  Wayland and 900 through Xwayland, nearly each with its two points, and none waited for good.
