- `capture` takes `still_ms`: it waits until what it captures was not drawn again for that long,
  `wait_ms` at most, 5 s by default, and `still` in its result says which it was.
- `capture` takes `max_size`, the most pixels on the image's longer side: a larger image is scaled
  down, and `pointer` still finds its points.
