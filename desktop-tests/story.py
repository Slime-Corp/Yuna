# What the test machine proves, in order (docs/rules/test-machine.md). NixOS's test driver runs it, and gives
# `machine`, `subtest` and `retry`: https://nixos.org/manual/nixos/stable/#sec-nixos-tests
import json
import shlex
from datetime import timedelta

# Weston's background, in machine.nix, and what the client below fills its screen with.
BACKGROUND = "336699"
WHITE = "ffffff"
SOON = timedelta(seconds=30)


def run(command: str) -> str:
    """Runs a command that must succeed, and soon: one that waits for ever would take the journal with it."""
    return machine.succeed(command, timeout=SOON)


def play(line: str) -> None:
    """Plays a line on the machine's keyboard or mouse (input.py)."""
    run(f"echo {shlex.quote(line)} > /run/played-input")


def refreshes(screen: int, seconds: float, meanwhile: str = "true") -> list:
    """The pictures that a screen shows for so long (refreshes.py), while a command runs half a second in."""
    shown = json.loads(
        run(
            f"refreshes {screen} {seconds} {BACKGROUND} {WHITE} & sleep 0.5; {{ {meanwhile}; }} >&2; wait $!"
        )
    )
    machine.log(f"screen {screen} showed {shown}")
    return shown


def pictures(shown: list) -> list[str]:
    return [seen["picture"] for seen in shown]


def wait_for_picture(picture: str, screen: int = 0) -> None:
    with machine.nested(f"waiting for {picture} on screen {screen}"):
        retry(lambda _last: pictures(refreshes(screen, 0.7))[-1:] == [picture], SOON)


def start(unit: str, command: str) -> None:
    """Starts a client of alice's compositor, its output in the journal."""
    run(
        f"systemd-run --unit={unit} --uid=alice --setenv=XDG_RUNTIME_DIR=/run/user/1000"
        f" --setenv=WAYLAND_DISPLAY=played --setenv=PATH=/run/current-system/sw/bin {command}"
    )


def wait_for_line(unit: str, text: str) -> None:
    machine.wait_until_succeeds(f"journalctl --unit={unit} --grep={shlex.quote(text)}", timeout=SOON)


def story() -> None:
    with subtest("Yuna's own calls read the played screens, turn one off and light it"):
        machine.wait_for_unit("played-screens.service", timeout=SOON)
        # The machine's only card. greetd shows its login on the console, which takes no display: nobody holds it yet.
        device = run("ls /dev/dri/card*").strip()
        described = run(f"timeout 20 describe {device} --light").splitlines()
        for line in described:
            machine.log(line)
        assert described[0] == "driver vkms", described
        connectors = [line for line in described if line.startswith("connector ")]
        assert len([line for line in connectors if " Connected:" in line and " CRTC_ID=" in line]) == 2, connectors
        planes = [line for line in described if line.startswith("plane ")]
        kinds = sorted(word for line in planes for word in line.split() if word.startswith("type="))
        assert kinds == ["type=Cursor", "type=Cursor", "type=Primary", "type=Primary"], planes
        assert all(" IN_FORMATS=" in line and " rotation=rotate-0 " in line for line in planes), planes
        assert any(line.startswith("  mode 1024x768 ") for line in described), described
        name = described[-1].split()[1]
        assert name.startswith("Virtual-"), described
        assert described[-2:] == [f"turned off {name}", f"lit {name} at 1024x768"], described

    with subtest("the monitors do what they owe the core, and one leaves while the other changes mode"):
        status = "/sys/kernel/config/vkms/played/connectors/connector1/status"
        for line in run(f"timeout 25 screens {device} --seconds 3 --unplug {status} 2>&1").splitlines():
            machine.log(line)

    with subtest("a user logs in through greetd, by the keyboard, and the compositor takes the screens"):
        machine.wait_for_unit("greetd.service", timeout=SOON)
        machine.wait_for_file("/run/played-input", timeout=SOON)
        machine.wait_until_tty_matches("1", "login: ", timeout=SOON)
        play("type alice")
        play("key ENTER")
        machine.wait_until_tty_matches("1", "Password: ", timeout=SOON)
        play("type tests")
        play("key ENTER")
        machine.wait_for_file("/run/user/1000/played", timeout=SOON)
        session = run("loginctl show-seat seat0 --property=ActiveSession --value").strip()
        properties = run(f"loginctl show-session {session}").splitlines()
        for expected in ["Name=alice", "VTNr=1", "Service=greetd", "Active=yes"]:
            assert expected in properties, properties

    with subtest("Vulkan on the processor draws what both screens show"):
        run("journalctl --identifier=weston --grep='Vulkan device: .llvmpipe'")
        run("journalctl --identifier=weston --grep='Using Vulkan renderer'")
        for screen in [0, 1]:
            wait_for_picture(BACKGROUND, screen)

    with subtest("a screen is unplugged, then plugged again"):
        status = "/sys/kernel/config/vkms/played/connectors/connector1/status"
        run(f"echo 2 > {status}")
        retry(lambda _last: refreshes(1, 0.7) == [], SOON)
        run(f"echo 1 > {status}")
        wait_for_picture(BACKGROUND, 1)

    with subtest("the keyboard and the mouse reach a client"):
        start("wev", "stdbuf --output=L wev")
        wait_for_line("wev", "wl_keyboard.* enter")
        play("move 40 30")
        wait_for_line("wev", "wl_pointer.* enter")
        play("move 40 30")
        play("click")
        play("type yuna")
        wait_for_line("wev", "wl_pointer.* motion")
        wait_for_line("wev", "wl_pointer.* button")
        for letter in "yuna":
            wait_for_line("wev", f"utf8: '{letter}'")
        run("systemctl stop wev")

    with subtest("a black frame put on purpose is seen, and none is seen without it"):
        start("coloured", "coloured")
        machine.wait_for_file("/run/user/1000/colours", timeout=SOON)
        run(f"echo {WHITE} > /run/user/1000/colours")
        # The mouse's cursor is a part of the picture: it goes to the other screen, by steps, since one that
        # would leave both screens at once was seen to stay on the first.
        for _ in range(10):
            play("move 200 0")
        wait_for_picture(WHITE)
        # A tenth of a second: a client that stops for two refreshes still shows it.
        colours = "/run/user/1000/colours"
        shown = refreshes(0, 2, f"echo 000000 > {colours}; sleep 0.1; echo {WHITE} > {colours}")
        assert pictures(shown) == [WHITE, "black", WHITE], shown

        def every_refresh_read(_last: bool) -> bool:
            shown = refreshes(0, 2)
            assert set(pictures(shown)) == {WHITE}, shown
            return all(seen["unread"] == 0 for seen in shown)

        retry(every_refresh_read, SOON)

    with subtest("the two consoles are switched, there and back"):
        play("key LEFTCTRL+LEFTALT+F2")
        machine.wait_until_succeeds("grep --line-regexp tty2 /sys/class/tty/tty0/active", timeout=SOON)
        machine.wait_until_succeeds(f"loginctl show-session {session} | grep Active=no", timeout=SOON)
        retry(lambda _last: pictures(refreshes(0, 0.7))[-1:] not in ([], [WHITE]), SOON)
        play("key LEFTCTRL+LEFTALT+F1")
        machine.wait_until_succeeds(f"loginctl show-session {session} | grep Active=yes", timeout=SOON)
        wait_for_picture(WHITE)

    with subtest("logind is asked to sleep, and says so before and after"):
        # The kernel stops every program for a second, then wakes. No deeper: the folders that the machine
        # shares with its host refuse to sleep.
        run("echo 1 > /sys/module/suspend/parameters/pm_test_delay")
        run("echo freezer > /sys/power/pm_test")
        run(
            "systemd-run --unit=signals busctl monitor"
            " --match=\"type='signal',interface='org.freedesktop.login1.Manager',member='PrepareForSleep'\""
        )
        wait_for_line("signals", "Monitoring bus")
        run("systemctl suspend")
        wait_for_line("signals", "BOOLEAN true")
        wait_for_line("signals", "BOOLEAN false")
        # logind says so after a sleep that failed too.
        run("journalctl --dmesg --grep='PM: suspend debug: Waiting for 1 second'")
        wait_for_picture(WHITE)

    with subtest("a compositor that is killed is seen from outside"):
        shown = refreshes(0, 3, "pkill --signal=KILL --exact weston")
        assert pictures(shown)[0] == WHITE and pictures(shown)[1:] and WHITE not in pictures(shown)[1:], shown
        machine.wait_until_tty_matches("1", "login: ", timeout=SOON)


try:
    story()
finally:
    # Beside the driver's own log, which holds what a machine that no longer answers had said.
    machine.execute("journalctl --boot --output=short-precise --no-pager > /tmp/journal.txt", timeout=SOON)
    machine.copy_from_machine("/tmp/journal.txt")
