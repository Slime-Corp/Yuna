# The configuration

<!-- Written by `cargo run -p yuna-config --example reference`: change crates/yuna-config/src, never this page. -->

Everything that Yuna's configuration sets, with what holds without it. [`example.kdl`](example.kdl) is a whole file, and
[the rules](rules/configuration.md) say why it is so.

The file is `yuna/config.kdl` in `XDG_CONFIG_HOME`, else in `~/.config`, in [KDL 2.0](https://kdl.dev). Yuna reads it once, as it
starts, and never writes it. `yuna --check-config` says what is wrong in it, by line and column, and starts nothing.

A setting that Yuna does not know, or whose value it does not take, is an error: it keeps its default, and the rest of the file
holds. One marked *not built yet* is read, told by a warning, and does nothing. Each setting is given once, unless it says otherwise.
A colon after a name below stands for the braces of the file: `layout: gaps` is `layout { gaps 6; }`.

## `output`

A monitor, by the connector it is plugged in, such as "DP-2". Once for each monitor.

*Not built yet: M2.35.*

- Written: the connector's name, then a block. Example: `output "DP-2" { scale 1.5; }`
- Without it: each monitor's own mode, side by side

| Setting | Written | Without it | What it does |
|---|---|---|---|
| `mode` | a text, "WIDTHxHEIGHT@RATE" or "WIDTHxHEIGHT", in pixels and Hz; `mode "3840x2160@240"` | the mode that the monitor prefers | Its size and its rate. The monitor's nearest rate is taken. |
| `scale` | a number from 0.25 to 8; `scale 1.5` | chosen from the monitor's size | How many of its pixels one logical pixel spans, taken at the nearest 120th. |
| `position` | `x=` and `y=`, whole numbers of logical pixels; `position x=2560 y=0` | to the right of the others | Where its top-left corner is among the monitors. |
| `transform` | "normal" or "90" or "180" or "270"; `transform "90"` | not turned | Turned by this many degrees, counter-clockwise. *Not built yet: M2.36.* |
| `off` | nothing: its name turns it on; `off` | lit | Left dark, as if it were unplugged. |

## `workspace`

A workspace that always exists, by its name, a text: "1" is a name like another. The first of the file is shown. Once for each, 100 at most.

- Written: its name, then a block, which may be left out. Example: `workspace "1" { open-on-output "DP-2"; }`
- Without it: no named workspace

| Setting | Written | Without it | What it does |
|---|---|---|---|
| `open-on-output` | a connector's name; `open-on-output "DP-2"` | the first monitor | The monitor it opens on. While that one is unplugged, the workspace is on another. |

## `input`

The keyboards, the mice and the touchpads.

*Not built yet: M2.33.*

- Written: a block. Example: `input { }`
- Without it: what its settings say

| Setting | Written | Without it | What it does |
|---|---|---|---|
| `keyboard` | a block | | Every keyboard. |
| `keyboard: xkb` | a block | | What the keys type, by XKB's names. |
| `keyboard: xkb: layout` | a text, one layout or several joined by commas; `layout "ca,us"` | the machine's, `XKB_DEFAULT_LAYOUT`, else "us" | XKB's name of the layout. `switch-keyboard-layout` goes through several. |
| `keyboard: xkb: variant` | a text, one variant for each layout, joined by commas; `variant "multix"` | each layout's own | XKB's name of a layout's variant. |
| `keyboard: xkb: options` | a text, XKB's options joined by commas; `options "ctrl:nocaps"` | none | What XKB changes in every layout, such as Caps Lock made a Ctrl. |
| `keyboard: repeat-delay` | a whole number of milliseconds from 1 to 10000; `repeat-delay 300` | `repeat-delay 600` | How long a key is held before it repeats. |
| `keyboard: repeat-rate` | a whole number from 0 to 200; `repeat-rate 40` | `repeat-rate 25` | How many times a second a held key repeats; 0, never. |
| `mouse` | a block | | Every mouse. |
| `mouse: accel-profile` | "flat" or "adaptive"; `accel-profile "flat"` | the mouse's own | With "flat" the pointer goes as far as the hand, whatever its speed; with "adaptive", farther when the hand is faster. |
| `mouse: accel-speed` | a number from -1 to 1; `accel-speed 0.2` | `accel-speed 0` | How fast the pointer goes: -1 is the slowest. |
| `mouse: natural-scroll` | nothing: its name turns it on; `natural-scroll` | off | What is shown follows the wheel, rather than the other way. |
| `touchpad` | a block | | Every touchpad. |
| `touchpad: accel-profile` | "flat" or "adaptive"; `accel-profile "adaptive"` | the touchpad's own | With "flat" the pointer goes as far as the hand, whatever its speed; with "adaptive", farther when the hand is faster. |
| `touchpad: accel-speed` | a number from -1 to 1; `accel-speed 0.2` | `accel-speed 0` | How fast the pointer goes: -1 is the slowest. |
| `touchpad: natural-scroll` | nothing: its name turns it on; `natural-scroll` | off | What is shown follows the fingers, rather than the other way. |

## `cursor`

The cursor that programs only name, an arrow or a hand.

- Written: a block. Example: `cursor { size 24; }`
- Without it: what its settings say

| Setting | Written | Without it | What it does |
|---|---|---|---|
| `theme` | a text, the theme's folder; `theme "phinger-cursors-dark"` | the machine's, `XCURSOR_THEME`, else "default" | The theme that draws the cursors. Without it on the machine, Yuna's own arrow shows. |
| `size` | a whole number of logical pixels from 1 to 512; `size 32` | the machine's, `XCURSOR_SIZE`, else 24 | The cursor's size: the theme's nearest is drawn. |

## `layout`

How windows are laid out.

- Written: a block. Example: `layout { gaps 6; }`
- Without it: what its settings say

| Setting | Written | Without it | What it does |
|---|---|---|---|
| `tiling` | "scrolling" or "dwindle"; `tiling "scrolling"` | `tiling "dwindle"` | How a new workspace lays its windows out: "scrolling" puts them in columns side by side, on a strip that scrolls; with "dwindle" each new one splits the space of the window that has the focus. |
| `gaps` | a number of logical pixels from 0 to 200, or `inner=` and `outer=`; `gaps inner=6 outer=12` | `gaps 16` | The space between two windows, `inner`, and at the screen's edges, `outer`; one number for both. An `outer` of its own waits for M2.42: `inner` is taken for both until then. |
| `default-column-width` | a block that holds `proportion`, a share of the screen from 0.05 to 1, or `fixed`, a number of logical pixels from 100 to 100000; `default-column-width { fixed 1200; }` | `default-column-width { proportion 0.5; }` | A new column's width. A column alone fills the screen. |
| `preset-column-widths` | a block of `proportion`, shares of the screen from 0.05 to 1, and `fixed`, numbers of logical pixels from 100 to 100000, 16 at most; `preset-column-widths { proportion 0.5; proportion 1; }` | a third, a half, two thirds, the whole | What `cycle-width` goes through. *Not built yet: M2.33.* |
| `preset-window-heights` | a block of `proportion`, shares of the screen from 0.05 to 1, and `fixed`, numbers of logical pixels from 100 to 100000, 16 at most; `preset-window-heights { proportion 0.5; proportion 1; }` | a third, a half, two thirds | What `cycle-height` goes through. *Not built yet: M2.42.* |
| `border` | a block | | The line around each window. *Not built yet: Stage 6, with the effects.* |
| `border: width` | a number of logical pixels from 0 to 100; `width 2` | `width 0` | How thick it is; 0 for none. |
| `border: active-color` | a text, "#rrggbb", or "#rrggbbaa" with its opacity; `active-color "#7aa2f7"` | `active-color "#3a3a3a"` | Around the window that has the focus. |
| `border: inactive-color` | a text, "#rrggbb", or "#rrggbbaa" with its opacity; `inactive-color "#1f1f1f80"` | `inactive-color "#1f1f1f"` | Around the others. |

## `animations`

How what changes moves.

- Written: a block. Example: `animations { reduced-motion; }`
- Without it: what its settings say

| Setting | Written | Without it | What it does |
|---|---|---|---|
| `off` | nothing: its name turns it on; `off` | animated | Everything changes at once. |
| `reduced-motion` | nothing: its name turns it on; `reduced-motion` | whole motion | Nothing crosses the screen, and fades stay. |
| `view-movement` | a block that holds `spring damping-ratio= stiffness=`; `view-movement { spring damping-ratio=0.8 stiffness=600; }` | `view-movement { spring damping-ratio=1 stiffness=800; }` | The view that slides along the columns. A damping ratio of 1, from 0.05 to 20, stops without a bounce, and a lower one bounces; a higher stiffness, from 1 to 100000, is faster. A spring that would take more than 1.5 s to cross the largest screen is an error. |
| `window-movement` | a block that holds `spring damping-ratio= stiffness=`; `window-movement { spring damping-ratio=0.8 stiffness=600; }` | `window-movement { spring damping-ratio=1 stiffness=800; }` | A window that goes to its new place, as `view-movement` is written. |
| `workspace-switch` | a block that holds `spring damping-ratio= stiffness=`; `workspace-switch { spring damping-ratio=1 stiffness=1200; }` | `workspace-switch { spring damping-ratio=1 stiffness=1000; }` | The slide from a workspace to another, as `view-movement` is written. |
| `special-fade` | a block | | A special workspace that comes and goes. |
| `special-fade: duration-ms` | a whole number of milliseconds from 1 to 1500; `duration-ms 150` | `duration-ms 200` | How long it takes; half of it with `reduced-motion`. |
| `special-fade: curve` | "linear" or "ease-out-quad" or "ease-out-cubic" or "ease-out-expo"; `curve "linear"` | `curve "ease-out-cubic"` | How it goes over that time, by CSS's names. |

## `environment`

Variables for the programs that Yuna starts, over those that they would have. The one that Java's windows need to show is always given, unless this block gives it.

*Not built yet: M2.32.*

- Written: a block of variables, each a name and a text. Example: `environment { NIXOS_OZONE_WL "1"; }`
- Without it: `environment { _JAVA_AWT_WM_NONREPARENTING "1"; }`

## `shell`

The desktop's shell: started with the session, and again if it falls.

*Not built yet: M2.32.*

- Written: a program, then its arguments, each a text. Example: `shell "amane" "run"`
- Without it: none

## `locker`

What locks the session, and the only program that may take over a screen whose locker died.

*Not built yet: M2.38.*

- Written: a program, then its arguments, each a text. Example: `locker "hyprlock" "--immediate-render"`
- Without it: none

## `spawn-at-startup`

A program started once with the session. Once for each program.

*Not built yet: M2.32.*

- Written: a program, then its arguments, each a text. Example: `spawn-at-startup "awww-daemon"`
- Without it: nothing

## `binds`

The keys. This block takes the place of Yuna's own keys, whole.

*Not built yet: M2.33.*

- Written: a block of keys, each with an action. Example: `binds { Mod+Q { close-window; }; }`
- Without it: [Yuna's own keys](#without-a-binds-block)

### Keys

A line is a key, then one action between braces: `Mod+Shift+K repeat=#false { close-window; }`.

- **The modifiers** are `Mod`, the Super key, `Ctrl`, `Alt` and `Shift`, joined by `+` before the key.
- **A key** is named by the character that it types without Shift, letter case aside, or by a name below. If none types it, it is
  the one at that place on a US keyboard.
- `repeat=#true` does the action again while the key is held, `repeat=#false` does it once. Without it, the actions that begin with
  `focus`, `move` or `change` repeat, and the others do not.
- `allow-when-locked=#true` lets the key work on the lock screen.
- `cooldown-ms=150` leaves that many milliseconds, 60000 at most, before the key acts again: for the wheel, whose every notch is a
  press.

A line in error binds nothing, and the others hold. Two lines on one key are an error, and the first holds. `Ctrl+Alt+F1` to
`Ctrl+Alt+F12` always change the console, and are bound to nothing else.

The names of keys:
`Space`, `Plus`, `Minus`, `Equal`, `Comma`, `Period`, `Slash`, `Backslash`, `Semicolon`, `Apostrophe`, `Grave`, `BracketLeft`, `BracketRight`, `Less`, `WheelScrollUp`, `WheelScrollDown`, `WheelScrollLeft`, `WheelScrollRight`, `Escape`, `Tab`, `Return`, `BackSpace`, `Delete`, `Insert`, `Home`, `End`, `Page_Up`, `Page_Down`, `Left`, `Right`, `Up`, `Down`, `Print`, `Pause`, `Menu`, `Scroll_Lock`, `Num_Lock`, `Caps_Lock`, `Super_L`, `Super_R`, `F1`, `F2`, `F3`, `F4`, `F5`, `F6`, `F7`, `F8`, `F9`, `F10`, `F11`, `F12`, `F13`, `F14`, `F15`, `F16`, `F17`, `F18`, `F19`, `F20`, `F21`, `F22`, `F23`, `F24`, `KP_0`, `KP_1`, `KP_2`, `KP_3`, `KP_4`, `KP_5`, `KP_6`, `KP_7`, `KP_8`, `KP_9`, `KP_Add`, `KP_Subtract`, `KP_Multiply`, `KP_Divide`, `KP_Decimal`, `KP_Enter`, `KP_Equal`, `XF86AudioRaiseVolume`, `XF86AudioLowerVolume`, `XF86AudioMute`, `XF86AudioMicMute`, `XF86AudioPlay`, `XF86AudioPause`, `XF86AudioStop`, `XF86AudioNext`, `XF86AudioPrev`, `XF86AudioRewind`, `XF86AudioForward`, `XF86AudioRecord`, `XF86AudioMedia`, `XF86MonBrightnessUp`, `XF86MonBrightnessDown`, `XF86KbdBrightnessUp`, `XF86KbdBrightnessDown`, `XF86KbdLightOnOff`, `XF86Display`, `XF86RFKill`, `XF86WLAN`, `XF86Bluetooth`, `XF86TouchpadToggle`, `XF86TouchpadOn`, `XF86TouchpadOff`, `XF86RotateWindows`, `XF86TaskPane`, `XF86PowerOff`, `XF86Sleep`, `XF86Suspend`, `XF86Hibernate`, `XF86WakeUp`, `XF86ScreenSaver`, `XF86Battery`, `XF86Eject`, `XF86Calculator`, `XF86Mail`, `XF86HomePage`, `XF86WWW`, `XF86Explorer`, `XF86MyComputer`, `XF86Documents`, `XF86Search`, `XF86Favorites`, `XF86Tools`, `XF86Launch0`, `XF86Launch1`, `XF86Launch2`, `XF86Launch3`, `XF86Launch4`, `XF86Launch5`, `XF86Launch6`, `XF86Launch7`, `XF86Launch8`, `XF86Launch9`, `XF86LaunchA`, `XF86LaunchB`, `XF86Back`, `XF86Forward`, `XF86Refresh`, `XF86Stop`, `XF86Copy`, `XF86Cut`, `XF86Paste`, `XF86Close`, `XF86Phone`, `XF86WebCam`.

### Actions

`yuna msg request` takes those that are built under the same names, with underscores.

| Action | Takes | What it does |
|---|---|---|
| `spawn "ghostty" "+new-window"` | a program, then its arguments, each a text | Starts a program with its arguments, without a shell. *Not built yet: M2.33.* |
| `spawn-terminal` | nothing | Starts the first terminal found of those that Yuna knows, for a session without a file of its own. *Not built yet: M2.33.* |
| `focus "left"` | "left", "right", "up" or "down" | Goes to the next window that way, or to the next screen. With `wrap=#true`, in columns, the last window leads back to the first. *`wrap` is not built yet: M2.33.* |
| `switch-focus-floating` | nothing | Goes from the floating windows to the others, and back. *Not built yet: M2.33.* |
| `focus-workspace "1"` | a workspace's name, such as "1" | Shows this workspace, on its own screen. |
| `focus-workspace-relative "up"` | "up" or "down" | Shows the previous workspace of the screen, or the next. |
| `move-focused "left"` | "left", "right", "up" or "down" | Moves the window, or its column, one place that way. |
| `join-or-leave-column "left"` | "left" or "right" | Puts a window alone in its column into the next one that way; takes any other out of its column. *Not built yet: M2.33.* |
| `move-window-to-workspace "1"` | a workspace's name, such as "1" | Moves the window to this workspace, and follows it. |
| `move-window-to-workspace-relative "up"` | "up" or "down" | Moves the window to the previous workspace of the screen, or the next, and follows it. *Not built yet: M2.33.* |
| `move-window-to-output "left"` | "left", "right", "up" or "down" | Moves the window to the screen that way, and follows it. *Not built yet: M2.33.* |
| `toggle-special "notes"` | a workspace's name, such as "1" | Shows this special workspace over the others, or hides it. |
| `move-window-to-special "notes"` | a workspace's name, such as "1" | Puts the window aside in this special workspace, without following it. |
| `add-workspace "music"` | a workspace's name, such as "1" | Adds an empty workspace of this name on the screen. |
| `remove-workspace "music"` | a workspace's name, such as "1" | Takes its name from a workspace, which goes once it is empty and not shown. |
| `close-window` | nothing | Asks the window to close. |
| `minimise` | nothing | Takes the window off the screen, until it is asked for again. |
| `toggle-floating` | nothing | Makes the window float over the others, or lays it out again. *Not built yet: M2.33.* |
| `set-floating #true` | #true or #false | Makes the window float, or not. |
| `set-floating-size 1280 720` | a width and a height, such as 1280 720 | Asks a floating window for this width and this height, in logical pixels. |
| `toggle-pinned` | nothing | Shows a floating window over every workspace of its screen, or on its own alone. *Not built yet: M2.33.* |
| `toggle-full-width` | nothing | Gives the window's column the screen's width, or its own. *Not built yet: M2.33.* |
| `set-full-width #true` | #true or #false | Gives the window's column the screen's width, or its own when `#false`. |
| `toggle-fullscreen` | nothing | Gives the window the whole screen, or its place back. *Not built yet: M2.33.* |
| `set-fullscreen #true` | #true or #false | Gives the window the whole screen, or its place back when `#false`. |
| `cycle-width "next"` | "next" or "previous" | Gives the column the next width of `preset-column-widths`, or the previous. In dwindle, the split moves, from M2.42. *Not built yet: M2.33.* |
| `change-width "+10%"` | a change from "-100%" to "+100%", such as "+10%" | Widens or narrows the column by this share of the screen. In dwindle, the split moves, from M2.42. *Not built yet: M2.33.* |
| `cycle-height "next"` | "next" or "previous" | Gives the window the next height of `preset-window-heights`, or the previous. *Not built yet: M2.42.* |
| `change-height "+10%"` | a change from "-100%" to "+100%", such as "+10%" | Makes the window taller or shorter by this share of the screen. *Not built yet: M2.42.* |
| `turn-split` | nothing | In dwindle, puts the two sides of the split one above the other, or side by side. *Not built yet: M2.42.* |
| `set-tiling "dwindle"` | "scrolling" or "dwindle" | Lays the workspace out in columns, or in dwindle. |
| `switch-keyboard-layout "next"` | "next" or "previous" | Types with the next layout of `xkb`, or the previous. *Not built yet: M2.33.* |
| `lock` | nothing | Locks the session. *Not built yet: M2.38.* |
| `log-out` | nothing | Ends the session. *Not built yet: M2.32.* |
| `turn-off-outputs` | nothing | Turns the screens off, until a key or the mouse moves. *Not built yet: M2.36.* |

### Without a `binds` block

```kdl
// Yuna's own keys, for a session without a `binds` block of its own: a terminal, a way out, and what it
// takes to reach every window. Ctrl+Alt+F1 to F12 always change the console.
Mod+Return { spawn-terminal; }
Mod+Shift+Escape { log-out; }
Mod+Q { close-window; }

Mod+Left { focus "left"; }
Mod+Right { focus "right"; }
Mod+Up { focus "up"; }
Mod+Down { focus "down"; }
Mod+Shift+Left { move-focused "left"; }
Mod+Shift+Right { move-focused "right"; }
Mod+Shift+Up { move-focused "up"; }
Mod+Shift+Down { move-focused "down"; }

Mod+Page_Up { focus-workspace-relative "up"; }
Mod+Page_Down { focus-workspace-relative "down"; }
Mod+V { toggle-floating; }
Mod+F { toggle-fullscreen; }
```
