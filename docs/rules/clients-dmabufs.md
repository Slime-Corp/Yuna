# The buffers that clients share through `linux-dmabuf`

Concerns: `crates/yuna-core/src/dmabuf.rs`, `crates/yuna-core/src/dmabuf`, `crates/yuna-wayland/src/linux_dmabuf.rs`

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

## Not built yet

- **Buffers in YUV, and planes that lie in several files**, with the next part of [M2.15](../plan/m2.15-the-other-protocols.md): Vulkan binds several
  memories to an image of several planes of pixels alone. Until then such a buffer is refused.
- **A tranche for the screen**, the formats that it shows without a copy, told to the surface that covers it: with
  [direct scanout](../plan/m2.37-direct-scanout.md), at Stage 2b. A headless Yuna has no such screen.

This page was written with M2.15.
