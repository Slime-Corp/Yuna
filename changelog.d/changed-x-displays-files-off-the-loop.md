- A disk that is slow to answer no longer stops a seat while Yuna makes or removes its X display's files in `/tmp`:
  the seat's windows are served meanwhile. `seat create` answers before the display is there, and the calls
  that follow wait for it, 5 s at most: past that, programs start without `DISPLAY`.
