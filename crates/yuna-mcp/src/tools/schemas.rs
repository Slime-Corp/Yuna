//! Every tool's definition, as `tools/list` gives it: its name, its title, its description and
//! the schema of its arguments, always in the same order. The descriptions are what a model
//! learns the tools from.
//!
//! Its neighbours: `arguments.rs` reads the properties each schema names, and the tests check
//! that it reads every one (the tests in `mod.rs`); the bounds the descriptions state are `mod.rs`'s,
//! and the dispatch's (`yuna_core::command`) for those on what an agent's seat asks.

use serde_json::{Value, json};

use super::{
    DEFAULT_CLIPBOARD_BYTES, DEFAULT_STILL_WAIT, MAX_CLIPBOARD_BYTES, MAX_CLIPBOARD_TEXT_BYTES,
    MAX_FRAMES_PER_REPLY, MAX_LOG_READ, MAX_RECORDS_PER_REPLY, MAX_WAIT, MAX_WINDOWS_PER_PAGE,
    TEXT_TYPES,
};
use crate::accessibility::MAX_NODES;
use crate::events::Kind;
use crate::programs::{DEFAULT_BOUND_MB, MIN_BOUND_MB};
use crate::{MAX_CLOSING_PIDS, MAX_SEATS, QUIET, WATCH};
use yuna_core::rest::{Cause, Source};
use yuna_core::{CLIPBOARD_TIMEOUT, KEPT_COMMITS, KEPT_FRAMES, KEPT_INPUTS, MAX_LAYOUT_NAME};
use yuna_core::{MAX_FINGERS, MAX_OUTPUT_PIXELS, MAX_OUTPUT_SIDE, MAX_WORKSPACE_NAME};
use yuna_socket::MAX_LINE;

/// What a seat's id means in a schema: every tool acts on one seat, which `clock` and `rest` may
/// leave out while one alone is live.
const SEAT_PROPERTY: &str = "the seat's handle, from `seat create`";

/// Every tool's definition, for `tools/list`, always in this order. A tool that only reads says so
/// in `readOnlyHint`: without it, Claude Code and Codex send a server's calls one at a time
/// (ADR-0222). `capture` does not have it yet: a second capture of a seat is refused while the
/// first is in flight, rather than wait its turn.
pub fn definitions() -> Value {
    let seat = json!({ "type": "integer", "minimum": 2, "description": SEAT_PROPERTY });
    let kind_names: Vec<&str> = Kind::ALL.iter().map(|kind| kind.name()).collect();
    let source_names: Vec<&str> = Source::ALL.iter().map(|source| source.name()).collect();
    let cause_names: Vec<&str> = Cause::ALL.iter().map(|cause| cause.name()).collect();
    // `seat create`'s output and `outputs create`'s take the same two (ADR-0049); `outputs
    // configure` takes them too, the output's own by default, and 0 for no VRR range.
    let vrr_min_create = "create: run under VRR, from this many refreshes a second up to rate, \
        which must be at least twice it; by default a fixed rate, or the server's default \
        output's range when rate is left out too";
    let hdr_create = "create: true announces the HDR colours of the owner's monitor, a \
        PG32UCDM; false, SDR; by default as the server's default output";
    let vrr_min = |minimum: u32, more: &str| {
        json!({ "type": "number", "minimum": minimum, "maximum": 500,
            "description": format!("{vrr_min_create}{more}") })
    };
    let hdr =
        |more: &str| json!({ "type": "boolean", "description": format!("{hdr_create}{more}") });
    let own = "; configure: the output's own by default";
    let watch_ms = json!({ "type": "integer", "minimum": 0, "maximum": MAX_WAIT.as_millis() as u64,
        "description": format!("how long the answer waits at most for what the call changes to be \
            still, from {}, {} by default; 0 answers at once, without changed. Refused on a manual \
            clock, but 0",
            QUIET.as_millis(), WATCH.as_millis()) });
    let changed = format!(
        "It is given once nothing was drawn again for {quiet} ms, and changed says what changed \
        meanwhile: windows_opened and windows_closed, whether the focus moved and \
        keyboard_window, the window it is on, and regions, what was drawn again, in the outputs' \
        logical units; still false says that it was still changing at watch_ms; anything false, \
        that nothing changed in the first {quiet} ms: a program slower to answer is waited for \
        with windows, events or accessibility. On a manual clock it is given at once, without \
        changed.",
        quiet = QUIET.as_millis()
    );
    json!([
        {
            "name": "seat",
            "title": "Seats",
            "description": format!("Create a seat of your own, list the seats, or close one. A seat \
                has its own pointer, keyboard, touchscreen if asked, focus and clipboard, its own outputs and workspaces, \
                and its own Wayland socket, which the programs it starts use; no input, focus \
                or clipboard of one seat reaches another. Create one first: every other tool takes \
                its handle, which clock and rest may leave out while one seat alone is live. Each \
                seat is served by a Yuna process of its own, whose pid create and list give; should \
                it end, its calls fail with the cause, its handle stays dead, and the other seats go \
                on: create another. list gives answering: false for one that is stuck, which close \
                ends all the same. {MAX_SEATS} seats are live at most. Closing it releases what it \
                holds, disconnects its windows, ends its programs and every process they started \
                (SIGTERM and SIGCONT, then SIGKILL 2 s later) and removes its outputs; it answers \
                once they are gone, in 3 s, with the pids it ended and those left running, \
                {MAX_CLOSING_PIDS} of each at most, and ended_count and left_running_count, their \
                whole counts. A stuck seat's Yuna is killed after 5 s, its programs with it, and \
                those lists then name that Yuna alone. \
                A seat, as create and list give it, names its containment from its first \
                program on, while its programs' init runs: namespace or tree, as spawn's \
                programs say; null before. yuna_socket is its IPC socket: a script calls these \
                same tools on it with yuna msg call, YUNA_SOCKET set to that path, without \
                seat; yuna msg --help says how."),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["create", "list", "close"] },
                    "width": { "type": "integer", "minimum": 1, "maximum": MAX_OUTPUT_SIDE,
                        "description": "create: its output's physical pixels; default 3840" },
                    "height": { "type": "integer", "minimum": 1, "maximum": MAX_OUTPUT_SIDE,
                        "description": "create: physical pixels; default 2160" },
                    "rate": { "type": "number", "minimum": 1, "maximum": 1000,
                        "description": "create: refreshes a second; default 240" },
                    "scale": { "type": "number", "minimum": 0.25, "maximum": 8,
                        "description": "create: physical pixels per logical unit, taken at its nearest \
                            120th; default 1.5" },
                    "vrr_min": vrr_min(1, ""),
                    "hdr": hdr(""),
                    "floating": { "type": "boolean",
                        "description": "create: true opens Wayland windows floating, at their \
                            own size; by default they tile, one alone filling the output" },
                    "touch": { "type": "boolean",
                        "description": "create: true gives the seat a touchscreen, for touch; \
                            false by default, as some programs look and act otherwise with one" },
                    "seat": { "type": "integer", "minimum": 2, "description": "close: its handle" }
                },
                "required": ["action"],
                "additionalProperties": false
            }
        },
        {
            "name": "outputs",
            "title": "Virtual outputs",
            "description": format!("List, create, configure or remove a seat's virtual outputs: \
                screens no monitor shows, drawn at their own size, rate and scale, at a fixed \
                rate or under VRR, announcing SDR or HDR colours. Windows open on the seat's \
                focused output. Coordinates are logical: physical pixels divided by the scale. \
                A seat keeps one output at least. An output's side is {MAX_OUTPUT_SIDE} pixels \
                at most, and a seat's outputs hold {MAX_OUTPUT_PIXELS} pixels at \
                most together, those of 16 at 3840 × 2160. list gives each output's VRR range \
                in Hz and the \
                monitor whose HDR colours it announces, each null when it has none. configure \
                changes an output as a monitor set to another mode, whole or not at all: it \
                keeps its top-left corner, the seat's outputs on its right move with its right \
                edge so that none overlaps it, and its windows are placed again in it; X11 \
                windows keep the scale their X server started with. create and configure \
                answer with the output as list gives it. lose_gpu has Yuna lose the GPU that it \
                draws the seat with, as a driver's reset does, to test what a program does then: \
                the next frame or capture fails, once, then all is drawn again and every window \
                keeps its picture. A program's own GPU context is not reset."),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string",
                        "enum": ["list", "create", "configure", "remove", "lose_gpu"] },
                    "seat": seat,
                    "width": { "type": "integer", "minimum": 1, "maximum": MAX_OUTPUT_SIDE,
                        "description": format!("create: physical pixels; default 3840{own}") },
                    "height": { "type": "integer", "minimum": 1, "maximum": MAX_OUTPUT_SIDE,
                        "description": format!("create: physical pixels; default 2160{own}") },
                    "rate": { "type": "number", "minimum": 1, "maximum": 1000,
                        "description": format!("create: refreshes a second; default 240{own}") },
                    "scale": { "type": "number", "minimum": 0.25, "maximum": 8,
                        "description": format!(
                            "create: physical pixels per logical unit, taken at its nearest 120th; \
                            default 1.5{own}") },
                    "vrr_min": vrr_min(0, &format!(
                        "{own}, kept when rate changes; 0 runs it at a fixed rate"
                    )),
                    "hdr": hdr(own),
                    "output": { "type": "integer",
                        "description": "remove, configure: the output's id" }
                },
                "required": ["action", "seat"],
                "additionalProperties": false
            }
        },
        {
            "name": "workspaces",
            "title": "Workspaces",
            "description": "List a seat's workspaces by output, with their ids and windows; \
                create or remove a named one; show one; or move a window to one, created if \
                needed. A removed workspace keeps its windows and its id, unnamed: a workspace \
                keeps its id for its life, as windows' and events' workspace_id give it. Every \
                action answers with the seat's workspaces by output, which stop before the \
                workspace that would take the reply past 1 MiB, the outputs after it listing \
                none, left_out_workspaces then counting those left out.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string",
                        "enum": ["list", "create", "remove", "focus", "move_window"] },
                    "seat": seat,
                    "name": { "type": "string", "minLength": 1, "maxLength": MAX_WORKSPACE_NAME,
                        "description": format!("create, remove, focus: the workspace's name, \
                            {MAX_WORKSPACE_NAME} bytes at most in UTF-8") },
                    "output": { "type": "integer",
                        "description": "create: the output it lives on; the focused one by default" },
                    "window": { "type": "integer", "description": "move_window: the window's id" },
                    "workspace": { "type": "string", "minLength": 1,
                        "maxLength": MAX_WORKSPACE_NAME,
                        "description": format!("move_window: the workspace's name, \
                            {MAX_WORKSPACE_NAME} bytes at most in UTF-8") }
                },
                "required": ["action", "seat"],
                "additionalProperties": false
            }
        },
        {
            "name": "spawn",
            "title": "Programs",
            "description": "Start a program on a seat, list a seat's programs, stop one, read \
                its log, or make it stuck or slow. A program gets its seat's Wayland socket and \
                X display, an environment without Yuna's own DISPLAY or the user's D-Bus, and a \
                log of its output and errors; its windows open on its seat. It runs on its \
                seat's throwaway home, never the user's: HOME names a folder the seat's \
                programs share, removed when the seat closes, with XDG_CONFIG_HOME, \
                XDG_DATA_HOME, XDG_CACHE_HOME and XDG_STATE_HOME inside it; a variable named in \
                env wins, to give a program a test profile, or the user's own home on purpose. env \
                {\"WAYLAND_DEBUG\": \"client\"} writes its Wayland trace to its log. A \
                program's tree is every process it started, those that left its process group \
                or its session included: it ends with its seat, and with Yuna however Yuna ends. \
                containment says how its seat holds it: namespace, in the seat's own user, PID \
                and mount namespaces, which its seat's programs share, with a /proc of their own, \
                so that a pid a program prints is its namespace's while pid here is the one Yuna \
                and the agent's shell see, and a setuid program such as sudo does not elevate; \
                tree, where the kernel refuses namespaces (Ubuntu's AppArmor, a container), the \
                same tree on the machine's own pids, where a setuid program elevates, a \
                program's kill -9 -1 reaches every process of the user's, the user's session \
                included, and the seat's init, should it be killed at the same moment as Yuna, \
                leaves its programs running. A start, stop, freeze, thaw or slow that the seat's \
                init does not answer within 5 s fails, and the seat's programs go on: one that \
                starts later is ended, one that freezes later goes on. A program has a bound on its memory, max_memory_mb. \
                memory says it: bound_mb; held_by: group, the program and all it started counted \
                together, and ended together by SIGKILL past the bound, its neighbours untouched unless \
                Yuna itself runs under a bound, which its seat's programs then share; \
                or process, where the user's systemd gives no control group: each of its \
                processes is bound alone, and one past the bound is refused memory, which most \
                programs end on; bound_reached: whether it was ended for its bound or the shared one, null when nothing \
                tells. list gives each program's state, \
                group_running, whether any process of its tree still runs, its log's size, its \
                run_percent (100 free, 0 frozen) and protocol_error: the last Wayland protocol \
                error one of its connections was ended for (interface, object, code, message), \
                null for none. pid is null for a program that ended before Yuna read it, \
                exit_code and signal both null when its end is unknown. A program's command \
                gives its arguments while they take 4 KiB, a NUL counted after each, the last \
                one given cut, and command_bytes their whole length in bytes. stop sends its whole \
                tree SIGTERM then SIGCONT, or SIGKILL with force. log gives text, the \
                bytes from to to of its output as UTF-8, invalid bytes replaced: max_bytes of \
                them, 64 KiB by default, 1 MiB at most, from the byte offset from since it \
                started, or its newest without from. Where the reply would pass 1 MiB, a \
                control character taking up to 7 bytes there, the text stops earlier, at a \
                character's edge: read on from to; without from, it starts later instead, \
                still ending at the newest byte. size is every byte it wrote, dropped \
                those its log did not keep: a log keeps its first 256 KiB and its newest 1 MiB, and \
                once the seat's logs hold 32 MiB together, a new program's 64 KiB of each, the \
                oldest programs ended with a longer log forgotten first; \
                ended is true once its output has closed. freeze stops its whole tree \
                (SIGSTOP), answered once every process is stopped, until thaw continues it \
                (SIGCONT); slow lets it run run_percent of each 100 ms and stops it the rest, on \
                real time whatever the clock, until thaw, freeze, stop or the end of its tree. A \
                frozen program reads no event: once its \
                Wayland socket's buffer fills, Yuna closes its connection, and events tells \
                client_left with reason not_reading. Logs go when the seat closes. \
                With accessibility, it joins its seat's accessibility bus, which the first such \
                program starts, and the accessibility tool reads its tree: GTK, Qt, AccessKit \
                (egui) and the ATK bridge's toolkits turn their accessibility on, and Yuna \
                turns Chromium's pages on once it joins the bus. It also gets its seat's own session bus, DBUS_SESSION_BUS_ADDRESS, \
                unless env gives one: a GApplication is then unique on its seat, a second \
                instance handing over to the first and exiting. Without accessibility, a program \
                runs with its toolkit's accessibility off and has no session bus.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string",
                        "enum": ["start", "list", "stop", "log", "freeze", "thaw", "slow"] },
                    "seat": seat,
                    "command": { "type": "array", "items": { "type": "string" }, "minItems": 1,
                        "description": "start: the program, found in PATH, and its arguments" },
                    "env": { "type": "object", "additionalProperties": { "type": "string" },
                        "description": "start: variables added to its environment" },
                    "cwd": { "type": "string", "description": "start: its working folder" },
                    "accessibility": { "type": "boolean",
                        "description": "start: on its seat's accessibility bus, its tree read \
                            by the accessibility tool, with its seat's session bus; false by \
                            default" },
                    "max_memory_mb": { "type": "integer", "minimum": 0, "maximum": u32::MAX,
                        "description": format!("start: the most memory it may take, in MiB: \
                            {MIN_BOUND_MB} at least, or 0 for no bound, for a program that \
                            reserves far more than it uses, as one built with AddressSanitizer \
                            does; {DEFAULT_BOUND_MB} by default, or half the machine's memory if \
                            that is less") },
                    "program": { "type": "integer",
                        "description": "stop, log, freeze, thaw, slow: the program's id" },
                    "force": { "type": "boolean",
                        "description": "stop: SIGKILL rather than SIGTERM" },
                    "from": { "type": "integer", "minimum": 0,
                        "description": "log: the first byte, an offset since it started; its \
                            newest bytes by default" },
                    "max_bytes": { "type": "integer", "minimum": 1, "maximum": MAX_LOG_READ,
                        "description": "log: how many bytes at most; 65536 by default" },
                    "run_percent": { "type": "integer", "minimum": 1, "maximum": 99,
                        "description": "slow: the share of each 100 ms it runs" }
                },
                "required": ["action", "seat"],
                "additionalProperties": false
            }
        },
        {
            "name": "windows",
            "title": "Windows",
            "annotations": { "readOnlyHint": true },
            "description": "List a seat's windows, in the order they opened: id, seat, shell \
                (xdg for a Wayland program's window, x11 for an X11 program's), application id \
                (an X11 window's WM_CLASS class; null when its client gave none), title, process \
                id, output, workspace_id: its workspace's, which it keeps for its life, named or \
                not, \
                workspace (null for an unnamed one), rect: the logical rectangle it is drawn at \
                now, or where its output's last frame drew it when that frame was sampled \
                later (null when its output's frame does not draw it), place: its rectangle in the layout, where it rests \
                once its motion ends (null when hidden), motion_ends_ns: when its output's \
                motion ends, on the clock's scale (null at rest), focus, floating, fullscreen, \
                minimised: out of the layout, drawn nowhere and sent nothing until focused \
                again, its output and place null, floating and fullscreen those it comes back \
                with, \
                unresponsive: an X11 window asked to close that left its ping unanswered 5 s. \
                A title, an app_id or a workspace is cut to 512 bytes, as events cut them. \
                With neither --animations nor --reduced-motion, rect is place and \
                motion_ends_ns null. With colour, each window also gives colours: one \
                entry for each of its surfaces that declared its colours through \
                color-management-v1, its own, then its subsurfaces' and its popups': the \
                surface's role, transfer function, primaries (a protocol name, else their \
                chromaticities), luminances in cd/m², target primaries and luminance, \
                max_cll, max_fall and rendering intent. With after, a window's id, or limit, \
                gives a page: the windows whose id is above after, in that order, limit at \
                most (128, its default and its most), and next, the last window given while more \
                match after it: give it as after for the next page; null on the last page, \
                where there is none (an after of null is no after). A window opened meanwhile \
                comes on a later page; one closed meanwhile is not listed. Without either, \
                every window, next given only when the reply stops: past a few hundred windows, \
                more than an agent's tool output takes. A reply, paged or not, stops before the \
                window that would take it past 1 MiB, some ten times Claude Code's 25,000 tokens \
                of tool output, and gives next then. With wait_ms, waits up to that long for a \
                window that matches the filters, after included, when none does yet, and for one \
                that matches to be placed by the layout.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "seat": seat,
                    "app_id": { "type": "string", "description": "only this application id: one of \
                        512 bytes at most finds the windows whose id, cut to 512 bytes as windows \
                        gives it, is it; a longer one is compared whole" },
                    "pid": { "type": "integer", "description": "only this client process" },
                    "colour": { "type": "boolean",
                        "description": "also give the colours each window's surfaces declared; \
                            false by default" },
                    "after": { "type": "integer", "minimum": 0,
                        "description": "the page's cursor: a window's id, or a reply's next; \
                            only the windows above it" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_WINDOWS_PER_PAGE,
                        "description": "how many windows the page lists at most; 128 by \
                            default once after is given" },
                    "wait_ms": { "type": "integer", "minimum": 0, "maximum": MAX_WAIT.as_millis(),
                        "description": "how long to wait for a match; 0 by default" }
                },
                "required": ["seat"],
                "additionalProperties": false
            }
        },
        {
            "name": "events",
            "title": "Events",
            "annotations": { "readOnlyHint": true },
            "description": "Wait for what happens on a seat, or read what happened since a \
                cursor, rather than asking in a loop. Each event gives seq, a number that grows \
                with each event of its seat and is never reused while the seat lives, so keep \
                one cursor for each seat; time_ns on the clock's scale; kind; and its fields; a \
                title, an app_id or a workspace is cut to 512 bytes. Yuna builds the events of \
                what changed at the end of each round, and at each events call, so that one \
                without after waits only for what comes after it; a window is told at most once \
                a build for each kind, and a window that opens and closes between two builds, \
                between two calls too, is told opened, then closed. Folded, the events give \
                what windows gives of each window but its rect, motion_ends_ns and colours, \
                which windows alone gives: one told opened is tiled, not fullscreen, \
                not minimised and answering until told otherwise, in the same build when it \
                opens so; and what workspaces gives of each workspace, its windows from \
                window_placed, but the order of the lists. Kinds: window_opened \
                (window, app_id, title, pid, shell); window_closed (window); window_changed \
                (window, title, app_id: either changed, however often since the last build); \
                window_placed (window, output, workspace_id, workspace, place: where it rests in \
                the layout changed, told once the layout is arranged); window_state_changed \
                (window, floating, fullscreen, minimised: any changed, all three as they are \
                now, as windows gives them); window_unresponsive (window: it \
                left a ping unanswered, as windows' unresponsive tells); window_responsive \
                (window: one told unresponsive answered a ping again); focus (window: the \
                seat's focus \
                moved, null for none); program_exited (program, exit_code or signal, the other \
                null, both null when its end is unknown); client_left (pid, program, reason, error: a Wayland connection of the \
                seat ended; reason protocol_error, with error's interface, object, code and \
                message; else error null, and reason closed: it left, sent what is not Wayland, or \
                asked at once for more than Yuna keeps; not_reading: Yuna ended it, more events \
                waiting than it keeps since it stopped reading, as for a program frozen while it \
                is typed to; or too_much_waiting: Yuna ended it, its \
                virtual devices doing too much while its keymap was read; pid as windows gives it; program null for a client of no \
                program, or one whose process had exited before Yuna accepted it); \
                client_refused (bound, refused: the seat's socket closed connections at once, \
                the seat serving bound clients already, its Xwayland apart; refused counts them \
                since the seat's last client_refused; told at the first refusal, and those that \
                follow together, a second after the last told, on the seat's clock); \
                output_added and output_changed (output, description: the output as outputs \
                gives it when the event was recorded, null if it was gone); output_removed \
                (output); workspace_added and workspace_changed (workspace_id, name, output, \
                shown: a workspace came to an output of the seat, or any of the three changed, \
                all as they are now, told once a build; a special workspace, which workspaces \
                does not list, is never told); workspace_removed (workspace_id). With after, a \
                seq of the seat's or a \
                reply's next, gives the events after it, only kinds when given, at most 256 a \
                reply, stopping before the event that would take the reply past 1 MiB; an after \
                past the seat's newest event is refused. next is the cursor to give next, the \
                last event given when more wait, else the seat's newest, and missed how many \
                events of the seat after the cursor its log, which keeps its last 1024, \
                dropped: read windows, a page at a time, and workspaces again then. Without after, no past event: the reply's \
                next reads what comes. With wait_ms, waits up to that long, on real time \
                whatever the clock, for a first event that matches, and answers once the round \
                that recorded it ends, or at once when the log dropped events after the \
                cursor; timed_out is true when none came. Yuna keeps nothing between calls: \
                the cursor is yours.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "seat": seat,
                    "after": { "type": "integer", "minimum": 0,
                        "description": "the cursor: an event's seq or a reply's next, of this \
                            seat; none for what comes from now" },
                    "kinds": { "type": "array", "minItems": 1,
                        "items": { "type": "string", "enum": kind_names },
                        "description": "only these kinds; every kind by default" },
                    "wait_ms": { "type": "integer", "minimum": 0, "maximum": MAX_WAIT.as_millis(),
                        "description": "how long to wait for a first event; 0 by default" }
                },
                "required": ["seat"],
                "additionalProperties": false
            }
        },
        {
            "name": "frames",
            "title": "Frames",
            "annotations": { "readOnlyHint": true },
            "description": format!("Read an output's frames: what made each, the input and the \
                commits it followed, and when it was shown. A frame is one refresh of the \
                output. Each gives seq, its number among the output's frames, the cursor; id, \
                an opaque number that names it, kept when its refresh is aimed again; outcome: \
                drawn, unchanged (nothing was damaged: the frame before shows on, and the \
                commits it covers are presented with it) or failed (the commits were \
                discarded); causes, among: {}; armed_ns, when its refresh was first armed, \
                ran_ns, when it ran, its deadline as last aimed, sampled_ns, the time its frame \
                shows the motion at, drawn_ns, when its drawing ended (null when not drawn), on \
                the clock's scale; boundary, the refresh it aimed at (seq, time_ns); \
                presented, the refresh it showed from (null when it failed), later than \
                boundary when late; late; inputs and commits, the numbers of the seat's inputs \
                and commits it covers, from first to before end: those since the output's \
                frame before. That is an order, not a cause: which input made which commit is \
                not known. The reply's inputs give each input those frames cover: seq, time_ns, \
                kind (motion, button, scroll, touch, key, modifiers, text), device, an object: kind \
                seat, the seat's own keyboard, pointer and touchscreen, or virtual, with program, the \
                program of the client whose virtual device sent it (null for none); and call, the pointer, touch or keyboard call that \
                sent it, as its reply numbers it (null for none); commits, each commit: seq, \
                time_ns (when Yuna applied it, once its buffer was drawn), program (null for none, or a client that left), window (null for \
                none), surface (its id in its client's protocol) and content (whether it \
                brought a buffer, never damage alone). With after, a frame's seq or a reply's \
                next, gives the frames after it, at most {MAX_FRAMES_PER_REPLY} a reply, and \
                fewer when their inputs or commits would pass {MAX_RECORDS_PER_REPLY}: a first \
                frame past that gives its latest, counted in left_out_inputs and \
                left_out_commits. next is the cursor to give next, the output's newest frame \
                when no more wait. The seat keeps its last {KEPT_FRAMES} frames, its outputs' \
                together, {KEPT_INPUTS} inputs and {KEPT_COMMITS} commits: missed counts the \
                output's frames after the cursor it dropped, missed_inputs and missed_commits \
                what the frames given cover that it dropped. Without after, no past frame: the \
                reply's next reads what comes; after 0 reads every frame kept. It never waits: \
                a frame comes at its output's refresh, on a manual clock once clock advance \
                passes it; an after past the newest frame is refused.", cause_names.join(", ")),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "seat": seat,
                    "output": { "type": "integer", "minimum": 1,
                        "description": "one of the seat's outputs, as outputs lists them" },
                    "after": { "type": "integer", "minimum": 0,
                        "description": "the cursor: a frame's seq or a reply's next, of this \
                            output; none for what comes from now" }
                },
                "required": ["seat", "output"],
                "additionalProperties": false
            }
        },
        {
            "name": "accessibility",
            "title": "Accessibility tree",
            "annotations": { "readOnlyHint": true },
            "description": "Find nodes of the accessibility trees of a seat's programs started \
                with spawn start and accessibility: true, a button by its name for one: each \
                node's window, app (its process id), role and name as AT-SPI gives them, \
                description, states, text and value, what a text field and a slider hold (the \
                text's first 1000 characters; null for a node that holds none), and rect, its rectangle in its output's logical units from \
                the output's top-left corner, the units pointer takes; to press it, give \
                pointer its name rather than its place. rect is null when Yuna cannot place the node right, and no_rect then says \
                why (no window, its window not drawn, its toolkit's units unknown): use the \
                keyboard then. Chromium's pages are read with accessibility: true alone, from \
                about a second after the program starts; until then, its note in apps says so. \
                name is a part of the node's name, \
                compared without regard to case; role an AT-SPI role name (button, check box, \
                text, frame, label…); states AT-SPI state names the node must all have \
                (focused, checked, sensitive, showing…). window or pid limit the walk to that \
                program's tree. A walk visits max_nodes nodes at most, 10000 by default, and \
                gives 256 nodes at most, more true past them; each program has 3 s to answer, \
                and one that does not is told so in apps, never holding the others; while it \
                still owes those replies and sends nothing, later calls do not ask it again and \
                tell it not answering. A reply gives apps first, then nodes, and stops before \
                the program or the node that would take it past 1 MiB, more true then, and \
                left_out_apps the programs left out of apps, when some are. With wait_ms, waits \
                up to that long for a node that matches and has a rect, or whose no_rect no \
                later walk changes (an application's root, a node without an area or whose \
                extents its toolkit refused, its window minimised or hidden), walking again as \
                the programs change; then it gives the \
                last whole walk's nodes, timed_out true. A program started without \
                accessibility is not on the bus.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "seat": seat,
                    "window": { "type": "integer", "description": "only this window's program" },
                    "pid": { "type": "integer", "description": "only this process's tree" },
                    "name": { "type": "string", "minLength": 1,
                        "description": "a part of the name, any case" },
                    "role": { "type": "string", "description": "an AT-SPI role name" },
                    "states": { "type": "array", "items": { "type": "string" },
                        "description": "AT-SPI state names the node must all have" },
                    "max_nodes": { "type": "integer", "minimum": 1, "maximum": MAX_NODES,
                        "description": "the most nodes visited; 10000 by default" },
                    "wait_ms": { "type": "integer", "minimum": 0, "maximum": MAX_WAIT.as_millis(),
                        "description": "how long to wait for a match placed, or never placeable; 0 by default" }
                },
                "required": ["seat"],
                "additionalProperties": false
            }
        },
        {
            "name": "capture",
            "title": "Capture",
            "description": "Capture what one of a seat's outputs shows, as a PNG image of its \
                newest frame: the one being drawn when a change is on its way, else the last \
                one drawn. All of the output, its first by default, a region of it, or a \
                window: what the output shows where the window is, what covers it included; \
                a hidden window is refused. By default at the logical size, where a pixel is \
                a logical unit, the units pointer takes; size physical gives every physical \
                pixel; max_size scales a larger image down, so that you need not: \
                units_per_pixel then tells by how much, and pointer still finds its points. \
                The result tells how the image maps to its output, logical = x + pixel \
                × units_per_pixel, and gives a capture id: pointer takes it, with x and y in \
                that image's pixels. still_ms waits first until what it captures was not drawn \
                again for that long, wait_ms at most, then captures it all the same, and still \
                says which it was. One capture of a seat at a time, and in all, those that wait for stillness aside, one more than \
                the machine encodes at once: past them, or while every encoder runs, a capture \
                is refused until one is answered. It comes once the clock reaches the boundary \
                its frame is presented at: on a manual clock, advance it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "seat": seat,
                    "output": { "type": "integer",
                        "description": "the output; the seat's first by default" },
                    "window": { "type": "integer",
                        "description": "a window's id, instead of an output or a region" },
                    "region": {
                        "type": "object",
                        "description": "a rectangle of the output, in whole logical units from \
                            its top-left corner",
                        "properties": {
                            "x": { "type": "integer", "minimum": 0 },
                            "y": { "type": "integer", "minimum": 0 },
                            "width": { "type": "integer", "minimum": 1 },
                            "height": { "type": "integer", "minimum": 1 }
                        },
                        "required": ["x", "y", "width", "height"],
                        "additionalProperties": false
                    },
                    "size": { "type": "string", "enum": ["logical", "physical"],
                        "description": "logical by default" },
                    "max_size": { "type": "integer", "minimum": 1, "maximum": u32::MAX,
                        "description": "the most pixels on the image's longer side: a larger image \
                            is scaled down to it, its shape kept" },
                    "cursor": { "type": "boolean",
                        "description": "whether the image shows the cursor, and the icon of a \
                            drag; false by default. A cursor that the program under the pointer \
                            only names, an arrow or a hand, is the machine's theme's, and none \
                            where no theme is installed" },
                    "still_ms": { "type": "integer", "minimum": 1,
                        "maximum": MAX_WAIT.as_millis() as u64,
                        "description": "how long the picture, its cursor aside, must have been still \
                            first" },
                    "wait_ms": { "type": "integer", "minimum": 1,
                        "maximum": MAX_WAIT.as_millis() as u64,
                        "description": format!("how long still_ms waits at most: {} by default",
                            DEFAULT_STILL_WAIT.as_millis()) }
                },
                "required": ["seat"],
                "additionalProperties": false
            }
        },
        {
            "name": "pointer",
            "title": "Pointer",
            "description": format!("Move, press, release, click or scroll a seat's pointer, or read \
                where it is. x and y are logical units from the top-left corner of one of the \
                seat's outputs, its first by default, which are a whole output's capture's \
                pixels at the logical size; with capture, they are pixels of that capture's \
                image, which Yuna maps to its output. press, release, click and scroll move \
                first when x and y are given. A press or a click aimed at a capture is refused \
                once what its image shows there may have been drawn again: capture again; in a \
                window that draws itself whole all the time, as some do while a caret blinks, \
                aim by name, or by the place the refusal gives. Instead of x and y, name or \
                role aims at the centre of an element of a program started with accessibility: \
                true: the only one shown that has exactly this name and this role, or, among \
                several, the only one that can take the focus; none while a program's tree \
                could not be read whole, or an element so named did not say its states, unless window \
                or pid leaves it out. The call then \
                waits until it is there, enabled for a press or a click, still, and under no \
                other window, wait_ms at most; else it fails, does nothing, and says what was \
                missing or which elements to choose between. The result tells the element. What \
                covers it inside its own window's picture is not known. A press focuses the \
                window under it. Drag in several calls: press, move, release. A release waits, about 1 s at most, for the \
                program to answer the pointer's last motion, and the calls after it wait too. \
                The result tells where the pointer is, \
                in the output's logical units whatever x and y were given in, the window under \
                it and the position on its surface, and the cursor its client last asked for; \
                and call, this call's number, which the inputs it sent give in frames. {changed}"),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string",
                        "enum": ["get", "move", "press", "release", "click", "scroll"] },
                    "seat": seat,
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "output": { "type": "integer", "description": "the output x and y are on" },
                    "capture": { "type": "integer",
                        "description": "a capture's id, among the seat's last 16: x and y are \
                            pixels of its image, instead of an output's units" },
                    "name": { "type": "string", "minLength": 1,
                        "description": "an element's whole name, as accessibility gives it, \
                            instead of x and y" },
                    "role": { "type": "string",
                        "description": "an element's AT-SPI role, such as button, with name or \
                            alone, instead of x and y" },
                    "window": { "type": "integer",
                        "description": "with name or role: only this window's elements" },
                    "pid": { "type": "integer",
                        "description": "with name or role: only this process's elements" },
                    "wait_ms": { "type": "integer", "minimum": 1, "maximum": MAX_WAIT.as_millis(),
                        "description": format!("with name or role: how long to wait for the \
                            element to be ready, {} by default. With watch_ms, {} at most \
                            together: after a long wait the answer may come sooner, or without \
                            changed", DEFAULT_STILL_WAIT.as_millis(), MAX_WAIT.as_millis()) },
                    "button": { "type": "string",
                        "enum": ["left", "right", "middle", "back", "forward"],
                        "description": "press, release, click: left by default" },
                    "dx": { "type": "number", "description": "scroll: wheel steps, right positive" },
                    "dy": { "type": "number", "description": "scroll: wheel steps, down positive" },
                    "watch_ms": watch_ms
                },
                "required": ["action", "seat"],
                "additionalProperties": false
            }
        },
        {
            "name": "touch",
            "title": "Touchscreen",
            "description": format!("Put fingers on a seat's touchscreen, move them and lift them, or \
                read which are down. The seat has one only if it was made with touch true (seat \
                create) or --touch. down puts a finger, move slides it, up lifts it where it is, tap \
                does down and up; cancel takes every finger away and has the programs forget what \
                they did, as when a screen finds that they were a palm. One finger: finger, x and y. \
                Several at once, for a pinch or a swipe: fingers, which the programs read as one \
                step; a call is done whole or not at all. A slide takes several moves: a program \
                sees only the places given. x and y are as pointer takes them, with output or \
                capture; a down or a tap aimed at a capture is refused once what it shows there may \
                have been drawn again. A finger put down focuses the window under it, and stays with \
                it until it is lifted, wherever it goes; the pointer does not move. {MAX_FINGERS} \
                fingers are down at most. The result gives fingers, those down, and those that this \
                call lifted with down false: each with its output, x and y in its logical units, its \
                window, surface_position, the position on the surface that it was put on, and \
                heard, false for one that no program hears: it is on none, on one that does not read \
                touch, which needs pointer, or on one that began to read it only since, which hears \
                the next finger put down; and call, this call's number, which the inputs it sent \
                give in frames. {changed}"),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string",
                        "enum": ["get", "down", "move", "up", "tap", "cancel"] },
                    "seat": seat,
                    "finger": { "type": "integer", "minimum": 0, "maximum": u32::MAX,
                        "description": "which finger, by a number of your choice; 0 by default" },
                    "x": { "type": "number", "description": "down, move, tap: its place across" },
                    "y": { "type": "number", "description": "down, move, tap: its place down" },
                    "fingers": { "type": "array", "minItems": 1, "maxItems": MAX_FINGERS,
                        "description": "several fingers at once, instead of finger, x and y; up \
                            takes no x nor y",
                        "items": {
                            "type": "object",
                            "properties": {
                                "finger": { "type": "integer", "minimum": 0, "maximum": u32::MAX },
                                "x": { "type": "number" },
                                "y": { "type": "number" }
                            },
                            "required": ["finger"],
                            "additionalProperties": false
                        } },
                    "output": { "type": "integer", "description": "the output x and y are on" },
                    "capture": { "type": "integer",
                        "description": "a capture's id, among the seat's last 16: x and y are \
                            pixels of its image, instead of an output's units" },
                    "watch_ms": watch_ms
                },
                "required": ["action", "seat"],
                "additionalProperties": false
            }
        },
        {
            "name": "keyboard",
            "title": "Keyboard",
            "description": format!("Press, release or tap keys on a seat's keyboard, type text, show \
                text being composed, or change its layout, to the window its keyboard is on, or \
                read where it is. Keys are named as XKB names them: Return, a, F5, BackSpace, \
                Left; a name presses a key that types that keysym, alone where one does, and \
                adds no modifier. tap takes keys joined by +, the last pressed while the others \
                are held: ctrl+shift+t; ctrl, shift, alt, super and altgr name modifiers. type \
                types text through the seat's layout, us unless changed, with Shift, AltGr and \
                the layout's own switch between its layouts, any character included: with one \
                its keys do not type, the text is committed whole to the text field there when it \
                speaks text-input-v3. preedit shows text being composed in that text field, as an input \
                method does, until the next type replaces it; empty text clears it. layout sets \
                the seat's XKB layout, variant and options, on the evdev rules and a pc105 \
                keyboard: fr, or us,ru with the option grp:alt_shift_toggle; every program of \
                the seat gets the new keymap; it is refused while a key is held, and for a \
                layout, variant or option XKB's rules do not know. The result tells the window \
                the keyboard is on and whether a text field is enabled there; get's and \
                layout's tell the seat's layout, variant and options too; and call, this call's \
                number, which the inputs it sent give in frames. A click focuses a window; the \
                keyboard follows it at the output's next refresh. {changed}"),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string",
                        "enum": ["get", "press", "release", "tap", "type", "preedit", "layout"] },
                    "seat": seat,
                    "key": { "type": "string", "minLength": 1,
                        "description": "press, release: the key's name" },
                    "keys": { "type": "string", "minLength": 1,
                        "description": "tap: keys joined by +" },
                    "text": { "type": "string",
                        "description": "type: the text; preedit: the text being composed" },
                    "layout": { "type": "string", "minLength": 1, "maxLength": MAX_LAYOUT_NAME,
                        "description": format!("layout: XKB's layouts, joined by commas, four \
                            at most: fr, us,ru; {MAX_LAYOUT_NAME} bytes at most in UTF-8") },
                    "variant": { "type": "string", "maxLength": MAX_LAYOUT_NAME,
                        "description": format!("layout: their variants, one for each layout, \
                            joined by commas; each layout's default when left out; \
                            {MAX_LAYOUT_NAME} bytes at most in UTF-8") },
                    "options": { "type": "string", "maxLength": MAX_LAYOUT_NAME,
                        "description": format!("layout: XKB's options, joined by commas, such \
                            as grp:alt_shift_toggle; none when left out; {MAX_LAYOUT_NAME} bytes \
                            at most in UTF-8") },
                    "watch_ms": watch_ms
                },
                "required": ["action", "seat"],
                "additionalProperties": false
            }
        },
        {
            "name": "clipboard",
            "title": "Clipboard",
            "description": format!("Read, set or clear a seat's clipboard, or its primary \
                selection, which its X11 and Wayland programs copy to and paste from alike. get \
                gives the MIME types the selection offers, none when it is empty, and the data of \
                one of them, mime, by default the first text type it offers of {text_types}, \
                null when it offers none: as text when it is UTF-8 with no control character \
                but tab, newline and carriage return, else in base64 with base64 true; at \
                most max_bytes, with truncated when there was more. It waits for the \
                program that copied to write the data, {timeout} s at most, then answers with \
                what came and timed_out. set holds the selection for you, offering text as \
                {agent_types}, until a program copies something else or clear; a program pastes \
                it while its window has the seat's keyboard, as any paste. clear empties the \
                selection, whoever copied it.",
                text_types = TEXT_TYPES.join(", "),
                timeout = CLIPBOARD_TIMEOUT.as_secs(),
                agent_types = yuna_core::AGENT_MIME_TYPES.join(", ")),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["get", "set", "clear"] },
                    "seat": seat,
                    "selection": { "type": "string", "enum": ["clipboard", "primary"],
                        "description": "clipboard by default; primary is the selection a middle \
                            click pastes" },
                    "mime": { "type": "string", "minLength": 1,
                        "description": "get: the MIME type to read, one the selection offers" },
                    "max_bytes": { "type": "integer", "minimum": 1,
                        "maximum": MAX_CLIPBOARD_BYTES,
                        "description": format!(
                            "get: the most bytes of data given; {DEFAULT_CLIPBOARD_BYTES} by \
                             default") },
                    "text": { "type": "string",
                        "description": format!(
                            "set: the text, {MAX_CLIPBOARD_TEXT_BYTES} bytes at most in UTF-8; \
                             the request's line, the text escaped as JSON included, is \
                             {MAX_LINE} bytes at most") }
                },
                "required": ["action", "seat"],
                "additionalProperties": false
            }
        },
        {
            "name": "clock",
            "title": "Clock",
            "description": "Read a seat's clock, on CLOCK_MONOTONIC's scale, in nanoseconds; or \
                advance it, when Yuna was started with --manual-clock, running every frame due \
                on the way. It never moves past real time. At rest, next_deadline_ns is null; \
                drawing is true while the GPU draws a frame, else absent. Each seat has its own.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["now", "advance"] },
                    "seat": { "type": "integer", "minimum": 2,
                        "description": "whose clock; the only live seat's by default" },
                    "by_ns": { "type": "integer", "minimum": 1,
                        "description": "advance: nanoseconds" },
                    "by_ms": { "type": "number", "exclusiveMinimum": 0,
                        "description": "advance: milliseconds, instead of by_ns" }
                },
                "required": ["action"],
                "additionalProperties": false
            }
        },
        {
            "name": "rest",
            "title": "Rest audit",
            "annotations": { "readOnlyHint": true },
            "description": format!("Name what woke Yuna and what made it draw: at rest, \
                nothing does. Without wait_ms, what was counted since Yuna started; with \
                wait_ms, what is counted in the next wait_ms of real time, whatever the clock, \
                answered at its end, this call's own timer left out, and the wake it caused \
                when nothing else woke Yuna with it; this call's request came before that \
                window and its reply goes after it. The timer of --rest-audit's log is never \
                counted, in a window or since Yuna started. It counts among the calls that wait, \
                and fails when its seat closes. since_ns and now_ns are the counts' start and \
                end on the clock's scale. wakes: the times the seat's Yuna woke. sources: \
                each source that woke it, with how many times: {}. clients: each client that \
                woke Yuna or made it draw, with pid, program (null for none), seat, xwayland \
                (its seat's Xwayland, the client of every X11 program there), wakes (times it \
                had something to send when the clients woke Yuna), commits and draws (frames \
                drawn with one of its commits among their causes: a commit that brought a \
                buffer, a window's first included, never one of damage or a frame callback \
                alone); clients_gone: the same \
                for the clients that left, together, with their count; \
                unnamed_client_wakes: the clients' wakes in which Yuna named none, out of \
                descriptors. x11_clients: each X11 program with a window whose X11 manager's \
                events woke Yuna, with pid (null without XRes), seat and wakes (rounds in which \
                the manager told Yuna of its windows), named while it has a window. programs: \
                each program whose output (output_wakes) or pace (pace_wakes) woke Yuna. \
                frames: the frames drawn; draw_causes: each cause with its frames, a frame \
                counted under each of its causes: {}. programs, clients and x11_clients stop, \
                in that order, before the entry that would take the reply past 1 MiB, \
                left_out_programs, left_out_clients and left_out_x11_clients then counting \
                those left out. With seat, only that seat's clients, \
                programs, sockets and the connections they refused, outputs' refreshes, Xwayland, accessibility and session buses (counted \
                together as accessibility_*) and \
                clipboard reads and writes, beside Yuna's own parts: \
                the fences of the clients' drawing, the ends of the outputs' frames, signals, \
                a test seam's waker, MCP's input and output, encoders, waiting calls, \
                captures' timers, the cursors read and their next pictures, \
                the programs' throttle, the hidden windows' frames, X11 answers and drags' \
                time limits; wakes and \
                unnamed_client_wakes are the whole Yuna's, an unnamed wake's client being \
                unknown.",
                source_names.join(", "), cause_names.join(", ")),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "seat": { "type": "integer", "minimum": 2,
                        "description": "whose Yuna, and only this seat's, beside Yuna's own parts; \
                            the only live seat's by default, with all its Yuna counted" },
                    "wait_ms": { "type": "integer", "minimum": 1, "maximum": MAX_WAIT.as_millis(),
                        "description": "count this long from now and answer then; by \
                            default, what was counted since Yuna started" }
                },
                "additionalProperties": false
            }
        }
    ])
}
