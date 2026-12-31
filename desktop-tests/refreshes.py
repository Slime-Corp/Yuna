"""Reads, from outside any compositor, the checksum that VKMS gives of each refresh of a screen.

    refreshes <screen> <seconds> [<colour, as 336699>]...

It prints a JSON list of the pictures shown, in their order: `picture`, its checksum, or `black` or the name of
one of these colours where it fills the whole screen; `refreshes`, how many it was read on; and `unread`, how many
went by unread just before it or while it stayed. A screen that is off refreshes nothing: it is waited for until the time is over.

The checksum is VKMS's, of the whole picture with its cursor (drivers/gpu/drm/vkms/vkms_composer.c): a CRC-32
that starts at 0 and is not inverted at its end, over four words of 16 bits a pixel, alpha, red, green and
blue. So the one of a black picture is known without any compositor, and is the same whether a compositor
drew black or nothing is shown at all.
"""

import glob
import json
import os
import re
import select
import struct
import sys
import time
import zlib


def checksum(colour: str, width: int, height: int) -> str:
    """The checksum of a screen of one colour, each of whose channels VKMS widens to 16 bits."""
    red, green, blue = (channel * 0x101 for channel in bytes.fromhex(colour))
    row = struct.pack("<4H", 0xFFFF, red, green, blue) * width
    value = 0xFFFFFFFF
    for _ in range(height):
        value = zlib.crc32(row, value)
    return f"0x{value ^ 0xFFFFFFFF:08x}"


def folder_of(screen: int) -> str:
    """The screen's folder in debugfs: the played device is the machine's only one."""
    found = {os.path.realpath(path) for path in glob.glob(f"/sys/kernel/debug/dri/*/crtc-{screen}")}
    if len(found) != 1:
        raise SystemExit(f"not one display device with a screen {screen}: {sorted(found)}")
    return found.pop()


def size_of(folder: str, screen: int) -> tuple[int, int]:
    with open(f"{os.path.dirname(folder)}/state", encoding="utf-8") as state:
        of_the_screen = state.read().split(f": crtc-{screen}\n", 1)[1]
    mode = re.search(r'\tmode: "[^"]*": \d+ \d+ (\d+) \d+ \d+ \d+ (\d+) ', of_the_screen)
    if mode is None:
        raise SystemExit(f"the state of screen {screen} names no mode")
    return int(mode[1]), int(mode[2])


def opened(folder: str, until: float) -> int | None:
    """The screen's checksums, once it is on."""
    while time.monotonic() < until:
        try:
            return os.open(f"{folder}/crc/data", os.O_RDONLY | os.O_NONBLOCK)
        except OSError:
            time.sleep(0.01)
    return None


def pictures(data: int, until: float) -> list[dict[str, str | int]]:
    shown: list[dict[str, str | int]] = []
    before = None
    waiting = select.poll()
    waiting.register(data, select.POLLIN)
    while (left := until - time.monotonic()) > 0:
        if not waiting.poll(left * 1000):
            break
        # One line at each read, and the nul that ends it: the refresh's number, then its checksum.
        number, picture = os.read(data, 256).decode().rstrip("\n\0").split()
        frame = int(number, 16)
        unread = 0 if before is None else frame - before - 1
        before = frame
        if not shown or shown[-1]["picture"] != picture:
            shown.append({"picture": picture, "refreshes": 0, "unread": 0})
        shown[-1]["refreshes"] = int(shown[-1]["refreshes"]) + 1
        shown[-1]["unread"] = int(shown[-1]["unread"]) + unread
    return shown


def main() -> None:
    screen, until = int(sys.argv[1]), time.monotonic() + float(sys.argv[2])
    colours = {"black": "000000"} | {colour: colour for colour in sys.argv[3:]}
    folder = folder_of(screen)
    with open(f"{folder}/crc/control", "w", encoding="utf-8") as control:
        control.write("auto")
    data = opened(folder, until)
    if data is None:
        print("[]")
        return
    size = size_of(folder, screen)
    shown = pictures(data, until)
    names = {checksum(colour, *size): name for name, colour in colours.items()}
    for run in shown:
        run["picture"] = names.get(str(run["picture"]), run["picture"])
    print(json.dumps(shown))


if __name__ == "__main__":
    main()
