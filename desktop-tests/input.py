"""A keyboard and a mouse made with uinput, which the kernel gives to the session as real ones.

They live as long as this service, and play each line written in /run/played-input:

    type hello          the letters, digits and spaces of a text
    key LEFTCTRL+C      keys held together, by their names in the kernel, without KEY_
    move 40 -10         the mouse, by this much
    click               its left button
"""

import os
import time

from evdev import UInput, ecodes

FIFO = "/run/played-input"
# Long enough for whoever reads the keyboard to see each change apart.
BETWEEN_EVENTS_S = 0.02


def press(device: UInput, codes: list[int]) -> None:
    """Presses these keys in this order, then lets them go in the other."""
    for value, order in [(1, codes), (0, codes[::-1])]:
        for code in order:
            device.write(ecodes.EV_KEY, code, value)
            device.syn()
            time.sleep(BETWEEN_EVENTS_S)


def key(name: str) -> int:
    return ecodes.ecodes[f"KEY_{name.upper()}"]


def play(line: str, keyboard: UInput, mouse: UInput) -> None:
    action, _, rest = line.partition(" ")
    if action == "type":
        for letter in rest:
            press(keyboard, [key("space" if letter == " " else letter)])
    elif action == "key":
        press(keyboard, [key(name) for name in rest.split("+")])
    elif action == "move":
        right, down = map(int, rest.split())
        mouse.write(ecodes.EV_REL, ecodes.REL_X, right)
        mouse.write(ecodes.EV_REL, ecodes.REL_Y, down)
        mouse.syn()
    elif action == "click":
        press(mouse, [ecodes.BTN_LEFT])
    else:
        raise ValueError(f"no such action: {line}")


def main() -> None:
    # Every key of an ordinary keyboard: udev calls a device with a few of them something else.
    keyboard = UInput({ecodes.EV_KEY: range(1, 128)}, name="played keyboard")
    mouse = UInput(
        {
            ecodes.EV_KEY: [ecodes.BTN_LEFT, ecodes.BTN_RIGHT],
            ecodes.EV_REL: [ecodes.REL_X, ecodes.REL_Y],
        },
        name="played mouse",
    )
    if os.path.exists(FIFO):
        os.remove(FIFO)
    os.mkfifo(FIFO)
    # Opened to write too, so that it never ends when a writer closes it.
    with open(os.open(FIFO, os.O_RDWR), encoding="utf-8") as lines:
        for line in lines:
            play(line.strip("\n"), keyboard, mouse)


if __name__ == "__main__":
    main()
