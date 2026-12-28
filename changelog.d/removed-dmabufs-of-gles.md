- `linux-dmabuf` takes fewer buffers than Smithay's renderer did (ADR-0233). On a GPU, no YUV format, nor a
  buffer whose planes lie in several files: a program that shares its video so must convert it. On
  the processor, ten formats of red, green and blue, each with its modifier told, where it took
  twenty-three.
- On the processor, `linux-dmabuf` is offered only where Yuna may open `/dev/udmabuf`. Elsewhere, a
  program that draws on a GPU with Mesa's Vulkan shows no window in Yuna: open that device to Yuna's
  user, or give Yuna the GPU with `--gpu`; the log says so at the start (ADR-0210).
