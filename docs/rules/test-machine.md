# The test machine, and its played screens

Concerns: `desktop-tests`, `scripts/desktop-tests.sh`, `.github/workflows/desktop-tests.yml`, `flake.nix`

The *test machine* is a small virtual machine, started by NixOS's own test framework, where what no headless test reaches runs: the
kernel's display calls, logind, a login, a switch of console, a sleep. Its screens are played by VKMS, a display driver of the
kernel's without a display; its keyboard and its mouse, by the kernel's `uinput`. `(owner)`: the owner decided it, and alone changes it.
The kernel is read at 7.4, Weston at 16.0.0; what is said to be seen ran in the machine.

## What runs in it

- **It is the one place where an agent runs a compositor on a display device**: its own, played, never the machine's that hosts it.
- **`scripts/desktop-tests.sh` runs it, in CI and by hand alike.** It refuses to run without `/dev/kvm`, or QEMU would play the processor too, and
  every wait would run out. On the owner's machine it runs alone among all virtual machines, on its two processors, without a window nor the GPU, once the
  temperature is read (owner). Refused: Nix's sandbox alone (`nix build`), which throws away the journal of a run that fails.
- **A failure leaves two files**, in CI as the job's artifact: the machine's journal, and the driver's log, which has the journal's lines as
  they came and is alone left by a machine that no longer answers.
- **Every wait and every command has a bound of seconds, and the whole story five minutes**: the framework's own are a quarter of an hour, or none,
  on a machine of CI's that others wait for.
- **Yuna's own calls to the display run in it first, before any login**: the crate `yuna-kms` alone is built for it, so that of the
  workspace only that crate and the two manifests at the root start a machine ([rules](the-kernels-display.md)). Its `Display` then does there what it does on the
  played kernel, a monitor unplugged as another changes mode included ([rules](driving-monitors.md)).
- **Until Yuna runs in it, a compositor of nixpkgs proves the machine**: Weston, whose Vulkan renderer takes the first driver it is
  given, and draws in buffers of the display's device, as Yuna will. wlroots, sway's base, takes the display device's own driver unless told to draw in
  software: that was not tried.

## What is judged from outside the compositor

- **A picture is judged by the checksum that VKMS gives of each refresh**, read by `desktop-tests/refreshes.py` in the kernel's debugfs: it goes on when the compositor is
  dead. Refused: a capture asked of the compositor, which has nothing to say of its own crash.
- **The checksum of a screen of one colour is computed, never recorded from a run**, by the kernel's own formula. So a test names the colour that it expects,
  and one that fails says which came. The mouse's cursor is a part of the picture: a test puts it on the other screen.
- **Black is what a screen shows when nothing is drawn on it**, the same checksum as a black picture. So nothing else in the tests is black: the background and the
  clients are of other colours.
- **A refresh that nobody read is counted** (`unread`): a test that says that no black was shown must have read them all.

## What VKMS and the machine cannot do

- **VKMS has no variable rate, no asynchronous flip, no scaling, no EDID and no code for sleep**, and refuses little. What it cannot refuse, `yuna-kms`'s played
  kernel does ([rules](driving-monitors.md)).
- **Lavapipe draws into a buffer that VKMS shows (seen)**: libgbm allocates it on VKMS's own device, and Vulkan imports its descriptor.
  Lavapipe offers the buffers' modifiers only where it may open `/dev/udmabuf`, which systemd gives to the user of the session at the screen: no group
  is needed.
- **Several screens, and one plugged or unplugged, come by configfs**: they are described before the device is enabled; then a connector's `status` alone
  changes. The module's own first device, which has one screen, is left out.
- **The sleep is the kernel's own rehearsal**: logind is asked, tells it before and after, and the kernel stops every program for a second. Past that, the
  folders that the machine shares with its host refuse to sleep: a driver's own sleep is not tried here.
- **logind lets a session's user switch consoles only where polkit runs**: without it, it answers `Permission denied` (seen).
