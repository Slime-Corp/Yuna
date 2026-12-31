# The buffers that clients share through `linux-dmabuf`

Concerns: `crates/yuna-core/src/dmabuf.rs`, `crates/yuna-core/src/dmabuf`, `crates/yuna-wayland/src/linux_dmabuf.rs`,
`crates/yuna-render/src/dmabuf.rs`, `crates/yuna-render/src/video.rs`, `crates/yuna-core/src/drawing/video_pipelines.rs`,
`crates/yuna-core/src/colour_representation.rs`, `crates/yuna-core/src/colour_representation/protocol.rs`, `crates/yuna-colour/src/video.rs`

Which formats are offered on the processor, and why each check of a file exists, is in
[ADR-0123](../adr/0123-the-headless-backend-virtual-outputs-llvmpipe-and-dmabufs.md) and in the module; when the renderer imports a
buffer, in [ADR-0210](../adr/0210-clients-dmabufs-with-vulkan-imported-while-shown-and-let-go-before-the-frame-that-no-longer-shows-them.md).

- **A buffer that Yuna cannot use never ends its client**, which hears `failed`, however it asked. One that asked with `create_immed` has its
  `wl_buffer` already: the buffer keeps its size, cut to the largest that Yuna draws, and names no memory; a surface that takes it shows nothing until its next one. The
  protocol lets a compositor end the client instead, as Yuna did: refused, since one image missing costs less than the program and its
  user's work ([ADR-0131](../adr/0131-bounds-on-what-a-client-or-an-agent-may-ask.md)). Checked by `a_surface_goes_on_after_a_buffer_refused`
  and `a_viewport_fits_a_buffer_refused_for_its_size`.
- **A lost GPU refuses no buffer**: it says nothing of it, and the buffer would stay empty for its whole life though the GPU comes back within
  a second. It is taken, and each frame that shows it imports it. Checked by `a_buffer_made_while_the_gpu_is_lost_is_shown`.
- **Nothing of a refused buffer is kept, its files least of all**: they may shrink, and reading one would then kill Yuna. Refused: keeping them behind a mark,
  which each reader of buffers would have to look at. Checked by `the_files_of_a_buffer_refused_are_closed`.
- **What the protocol calls an error ends the client**: an object used twice, a plane twice or left out, a format that is not offered, no size, a plane past its file's
  end. A modifier that is not offered for a format that is only fails, though the protocol calls it an error since its version 4: the client
  then shares its image another way. Checked by `what_breaks_the_protocol_is_the_error_it_names`.
- **A buffer is for the device that its client names**, Yuna's own if it names none; any other device's is refused. A client names the one that it was told, by the same
  number. Refused: looking whether two numbers are one GPU, its render node and its display, which no program known needs. Checked by
  `a_dmabuf_for_another_device_is_refused`.
- **Every surface is told the same, once**: one device reads all the buffers, for as long as Yuna runs. So nothing is kept of who asked.
- **The formats' table is one sealed file**, which every client maps and none can change. When it cannot be written, there is no `linux-dmabuf`, and clients share
  memory. Refused: the protocol's version without a table, one more way that no test would take. Checked by
  `the_table_lists_the_formats_and_never_changes`.
- **A `wl_buffer` carries Smithay's `Dmabuf`**, where the objects of Yuna's other modules [carry nothing](protocol-modules.md): Smithay's surfaces read it there until M2.16.
- **A video is taken in `NV12` and `P010`, the formats of hardware decoders, and in no other**: a plane of luma and one of chroma, of 8 bits or 10.
  Another comes once a program needs it.
- **Yuna turns a video's codes into colours itself**, each plane read as a texture of its own. Refused: Vulkan's conversion, `VkSamplerYcbcrConversion`, which wants
  a pipeline for each format, matrix and range, where [every pipeline is made before the frame that needs it](../adr/0206-the-vulkan-renderer-as-built-opaque-pieces-an-area-filter-and-a-closed-set-of-pipelines.md),
  and whose rounding Vulkan leaves to each driver. Checked against a plain model by `a_video_shows_the_colours_that_its_codes_stand_for`.
- **The pipelines that draw videos are compiled once a client makes a first video's buffer**, on a task, and the commits that show one wait for its end: a
  Yuna without a video is spared their 4 MiB, and no frame compiles them. Refused: with the others at the start, which every agent's Yuna would pay. After a loss of
  the GPU, they are compiled with the others, before the next frame, which shows the videos that were there. Those that fail are tried again by the next frames that show
  a video, three times in all. Checked by `a_first_video_waits_for_its_pipelines_and_no_frame_does`, `a_loss_lets_a_first_video_go_that_waits_for_its_pipelines`,
  `a_video_shown_is_drawn_by_the_next_renderer` and `videos_pipelines_that_failed_are_tried_again`.
- **A video whose client says nothing has BT.709's matrix in 8 bits and BT.2020's in 10**, of limited range: KWin's matrices, which programs are tried against. Its chroma
  is taken on the left column, as H.264's and most videos' is. Refused: guessing by the picture's size, which changes the colours of one film with its definition. The matrix
  alone is applied: a film in `P010` shows without its wide colours nor its HDR, which KWin shows, until Stage 5 converts them.
- **What a video's client says of its codes goes before the habits**, by `color-representation`: the matrix and the range, the chroma's place, or one of the two.
  Offered are KWin's pairs: BT.601, BT.709 and BT.2020, limited or full, and colours as they are. A commit that changes them redraws the whole surface. Checked by
  `a_video_is_drawn_as_its_client_says_that_it_is_coded` and `a_video_is_read_as_its_client_says_that_it_is_coded`.
- **What a client says must go with its buffer**: a video's matrix or a chroma's place on red, green and blue ends it, as does the reverse. It is judged as the commit is
  asked, on the buffer that comes with it or with the commit just before. KWin forgives the chroma's place: refused, as the protocol does. Any other buffer is not
  looked for: one that waits, or that a window took from its subsurface, may replace it. Checked by `what_does_not_go_with_a_buffer_ends_its_client_alone`
  and `a_video_that_waits_ends_no_client`.
- **A video's change is told to the scene wider than its client gives it** (`recoloured`): two columns and two rows share a chroma, which the filter spreads further, and
  old colours would stay around the change. Checked by `a_video_changed_in_part_leaves_no_old_colour_around_the_change`.
- **A buffer's planes lie in one file**; two descriptors of one file are one file. Vulkan can bind a video's planes apart, but
  RADV allows it for no layout that it shares, and lavapipe, which says that it does, crashes. Such a buffer fails, and its client lives.

## Not built yet

- **A tranche for the screen**, the formats that it shows without a copy, told to the surface that covers it: with
  [direct scanout](../plan/m2.37-direct-scanout.md), at Stage 2b. A headless Yuna has no such screen.

This page was written with M2.15.
