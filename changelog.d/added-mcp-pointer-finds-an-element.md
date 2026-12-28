- `pointer` takes an element's `name`, its `role`, or both, instead of `x` and `y`: it waits until
  the one element so named is there, enabled for a press, still, and under no other window, then
  acts at its centre and tells it in `element`. When it is not ready in `wait_ms`, 5 s by default,
  nothing is done, and the failure says what was missing.
- `accessibility` gives a node's `text` and `value`: what a text field holds, a slider's place.
