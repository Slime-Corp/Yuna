- Videos are shown as hardware decoders give them, in luma and chroma (`NV12` and `P010`), through `linux-dmabuf`:
  a player no longer has to convert each image. Their matrix is taken for BT.709's in 8 bits, and for BT.2020's
  in 10, whose wide colours and HDR are not shown yet.
