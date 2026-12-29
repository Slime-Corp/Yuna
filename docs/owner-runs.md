# The owner's runs

What the owner runs by hand, on the owner's own machines, after the owner's go
([ADR-0075](adr/0075-the-rivals-measured-headless-now-on-a-real-display-at-stage-2s-exit.md),
[ADR-0106](adr/0106-vulkan-alone-and-uwui-hosted-for-what-yuna-draws.md)). Agents never run
these: they take a display. Each run's files go back to the agent, which puts their figures in
[`measurements.md`](measurements.md).

Every command uses Nix with flakes and the package versions Yuna pins. Close games and builds first
if you can: the reports mark what other programs disturbed.

## 1. The Vulkan renderer's frame, on the laptop

What `yuna-render` costs on the lowest tier (M2.8b), which no agent reaches. Headless: it opens no
display, and takes about a minute on that GPU, once built.

```sh
nix run github:HoneySlatt/Yuna#compose -- --list                       # the AMD GPU's number, 0 below
nix run github:HoneySlatt/Yuna#compose -- --device 0 --size 1600x900 > compose.md
```

Bring back `compose.md`. Its last line says whether another program disturbed the run.

## 2. The first run on an Intel or an NVIDIA GPU

The day one of the owner's machines has one: Yuna is written for both and has run on neither
([ADR-0207](adr/0207-intel-and-nvidia-supported-by-design-said-unverified-until-they-run.md)).
Headless, with NVIDIA's own driver installed for an NVIDIA GPU; it opens no display.

```sh
nix run github:HoneySlatt/Yuna#compose -- --list > gpu-list.txt     # the GPU's number, 0 below
nix run github:HoneySlatt/Yuna#compose -- --device 0 --size 3840x2160 > gpu-compose.md
```

Bring back both files, and what the terminal says if a command fails. The steps for the desktop are
added here at Stage 2b.

## 3. The GPU hung by another program

What Yuna keeps when a program hangs the GPU, on the desktop with the AMD card. Tests lose Yuna's own device on
demand; only a real hang tells what the kernel's recovery takes from the programs that did nothing: a pause, or their
device too. That decides at Stage 2c whether an interface that hangs in a device of its own spares Yuna's.

**It may end the whole session, and in the worst case ask for a restart.** Save everything and close every program first,
then log in on a text console (Ctrl+Alt+F3). About two minutes, once built. In Yuna's folder:

```sh
nix develop
cargo build --release --bin yuna && cargo build --release -p yuna-render --example hang
export VK_DRIVER_FILES=$YUNA_VULKAN_DRIVERS
target/release/examples/hang /dev/dri/renderD128                    # a rehearsal: it must say "its shader ended"

target/release/yuna --headless --agent-seat --gpu > hang-yuna.log 2>&1 &
sleep 2; export YUNA_SOCKET=$(sed -n 's/^YUNA_SOCKET=//p' hang-yuna.log)
target/release/yuna msg call capture --to hang-before.png

target/release/examples/hang /dev/dri/renderD128 --hang > hang.txt 2>&1      # for real: 10 to 40 s
target/release/yuna msg call capture --to hang-after.png                     # if it says "capture again", again
target/release/yuna msg call capture --to hang-after.png
kill %1; journalctl -k -b --since -3min > hang-kernel.txt
```

Bring back `hang.txt`, `hang-yuna.log` and `hang-kernel.txt`, and say whether the two pictures are alike and what became of the
desktop on its own console. `renderD128` is the card on that machine; `ls -l /dev/dri/by-path` tells it.

## 4. The tours

At Stage 2's exit, with Yuna among the rivals: one command that runs every rival on the real
display in turn ([ADR-0075](adr/0075-the-rivals-measured-headless-now-on-a-real-display-at-stage-2s-exit.md)).
Its steps are written here once the bench can run it.
