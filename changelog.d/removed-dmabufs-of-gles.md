- `linux-dmabuf` takes fewer buffers than Smithay's renderer did (ADR-0233). On a GPU, no
  video but in `NV12` and `P010`, nor a buffer whose planes lie in several files: a program that shares its
  video otherwise must convert it. On the processor, twelve formats, each with its modifier told, where it
  took twenty-three.
- On the processor, `linux-dmabuf` is offered only where Yuna may open `/dev/udmabuf`. Elsewhere, a
  program that draws on a GPU with Mesa's Vulkan shows no window in Yuna: open that device to Yuna's
  user, or give Yuna the GPU with `--gpu`; the log says so at the start (ADR-0210).
