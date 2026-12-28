- `pointer` and `keyboard` answer an action once what it changes is still, and say what that is in
  `changed`: the windows opened and closed, whether the focus moved, the parts of the outputs drawn
  again, or that nothing changed. The answer comes 0.1 s after the last thing drawn, 1 s at most;
  `watch_ms` gives another limit, from 100, and 0 answers at once, as before. Nothing changes on a manual
  clock.
- `pointer` refuses a press or a click aimed at a capture whose image shows there what was drawn
  again since: capture again, or press the place the refusal gives, without the capture, in a window
  that draws itself whole all the time.
