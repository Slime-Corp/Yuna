- A disk that is slow to answer no longer stops a seat while Yuna makes or removes its X display's files in `/tmp`:
  the seat's windows are served meanwhile. `seat create` answers before the display is there, and `spawn start`
  waits for it, 5 s at most: past that, the program starts without `DISPLAY`.
