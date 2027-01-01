//! The outputs of a display's monitors: one for each that is plugged in and can be driven
//! ([the rules](../../../docs/rules/monitors-as-outputs.md)).
//!
//! [`State::follow_monitors`] looks at all of them, as Yuna starts and each time the backend says that something changed
//! ([`yuna_output::Backend::changed`]): a monitor plugged in, one that left, a link that became slower, a display that is
//! back with room for less. It goes from what is there to what should be, whatever happened, so that a change missed is made
//! up for by the next.
//!
//! The [`MonitorSettings`] are the user's, by connector. Without any, a monitor runs at the mode it prefers, at a scale that
//! its size gives, to the right of the others.

use yuna_output::{Changed, Mode, Monitor, Wanted};
use yuna_types::{OutputId, Point, Rect, Scale};

use crate::clock::Deadline;
use crate::drawing::recovery::{AGAIN_AFTER, MOST_TRIES};
use crate::output::{OutputMode, OutputState};
use crate::state::State;
use yuna_motion::Change;

/// What the user asks of the monitor plugged in one connector.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MonitorSettings {
    /// The connector, `DP-2`.
    pub name: String,
    /// The mode that it prefers, when none.
    pub mode: Option<MonitorMode>,
    /// Its size says, when none.
    pub scale: Option<Scale>,
    /// Its top-left corner, in logical pixels; to the right of the others when none.
    pub position: Option<(i32, i32)>,
    /// Left dark, as if it were unplugged, unless no other can be lit.
    pub off: bool,
}

/// A mode asked of a monitor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MonitorMode {
    /// In physical pixels.
    pub width: u32,
    /// In physical pixels.
    pub height: u32,
    /// In Hz: the monitor's nearest is taken, its highest when none is given.
    pub rate: Option<f64>,
}

/// How many pixels an inch of a desk's monitor has at scale 1, and an inch of a laptop's, which is looked at from nearer.
const DESK_DENSITY: f64 = 100.0;
const LAPTOP_DENSITY: f64 = 130.0;
/// The longest diagonal of a laptop's screen, in inches.
const LAPTOP_DIAGONAL: f64 = 20.0;
/// The densities that a monitor can have: one that says another lies about its size, as many projectors and some
/// televisions do.
const DENSITIES: std::ops::RangeInclusive<f64> = 40.0..=600.0;

/// The scale of a monitor of `millimetres` driven at `mode`, when its user asks none: the quarter nearest to what gives a
/// text the same size on every monitor, 1 at the least. 1 when it does not say its size.
fn scale_of((width, height): (u32, u32), mode: &Mode) -> Scale {
    let inches = f64::hypot(width.into(), height.into()) / 25.4;
    let density = f64::hypot(mode.width().into(), mode.height().into()) / inches;
    if !DENSITIES.contains(&density) {
        return Scale::ONE;
    }
    let plain = if inches < LAPTOP_DIAGONAL {
        LAPTOP_DENSITY
    } else {
        DESK_DENSITY
    };
    let quarters = (4.0 * density / plain).round();
    Scale::nearest((quarters / 4.0).max(1.0)).unwrap_or(Scale::ONE)
}

/// The mode of `monitor` that `settings` ask; the one it prefers when they ask none, or a size that it has not.
fn mode_of(monitor: &Monitor, settings: &MonitorSettings) -> Option<Mode> {
    let preferred = monitor.modes.first().copied();
    let Some(asked) = settings.mode else {
        return preferred;
    };
    let same_size = monitor.modes.iter().copied();
    let same_size =
        same_size.filter(|mode| (mode.width(), mode.height()) == (asked.width, asked.height));
    let found = match asked.rate {
        Some(rate) => same_size.min_by(|a, b| {
            let far = |mode: &Mode| (mode.rate() - rate).abs();
            far(a).total_cmp(&far(b))
        }),
        None => same_size.max_by(|a, b| a.rate().total_cmp(&b.rate())),
    };
    if found.is_none() {
        let (name, width, height) = (&monitor.identity.name, asked.width, asked.height);
        tracing::warn!(
            monitor = name,
            width,
            height,
            "a monitor has no mode of the size asked: it runs at the one that it prefers"
        );
    }
    found.or(preferred)
}

impl State {
    /// Goes from the outputs there are to those of the monitors plugged in, each at the user's settings.
    pub(crate) fn follow_monitors(&mut self, changed: Changed) {
        let plugged = self.outputs.monitors_plugged();
        let (off, on): (Vec<Monitor>, Vec<Monitor>) = plugged
            .iter()
            .cloned()
            .partition(|monitor| self.outputs.settings_of(&monitor.identity.name).off);
        let beyond_help = self.slow_down_the_dark(&plugged);
        self.open_monitors(&on);
        let is_beyond_help = |output: &OutputState| beyond_help.contains(&output.id);
        if self.outputs.iter().all(is_beyond_help) && !off.is_empty() {
            tracing::warn!("no other monitor can be lit: those set off are");
            self.open_monitors(&off);
        }
        // No window is left on a monitor where nobody sees it, while there is another.
        if !self.outputs.iter().all(is_beyond_help) {
            while let Some(index) = self.outputs.iter().position(is_beyond_help) {
                let (output, monitor) = (self.outputs[index].id.0, &self.outputs[index].name);
                tracing::warn!(output, monitor, "a monitor cannot be driven any more");
                self.drop_output(index);
            }
        }
        let is_any_there = !plugged.is_empty();
        if self.outputs.has_one_left(plugged) {
            self.speed_up_the_slowed();
        }
        self.place_monitors();
        if changed == Changed::Anew {
            self.try_the_failing_anew();
        }
        if changed == Changed::Anew || !self.outputs.is_empty() {
            self.outputs.looks = 0;
        }
        if is_any_there && self.outputs.is_empty() && self.outputs.looks < MOST_TRIES {
            tracing::warn!("no monitor is lit: they are asked again");
            self.outputs.looks += 1;
            let at = self.clock.now().saturating_add(AGAIN_AFTER);
            self.clock.arm(Deadline::Again, at);
        }
    }

    /// [`Deadline::Again`]: looks at the monitors again if each was refused as it was opened. Nothing else would: no output
    /// is left whose frame would be tried.
    pub(crate) fn look_for_a_monitor(&mut self) {
        if self.outputs.is_empty() && self.outputs.looks > 0 {
            self.follow_monitors(Changed::Refused);
        }
    }

    /// Opens an output on each of `monitors` that has none and that the display can drive beside the others. If one can be,
    /// those set off leave it their place.
    fn open_monitors(&mut self, monitors: &[Monitor]) {
        let mut wanted: Vec<(Wanted, Scale)> = Vec::new();
        for monitor in monitors {
            let name = &monitor.identity.name;
            if self.outputs.iter().any(|output| output.name == *name) {
                continue;
            }
            let settings = self.outputs.settings_of(name);
            let Some(mode) = mode_of(monitor, &settings) else {
                continue;
            };
            let scale = settings
                .scale
                .unwrap_or_else(|| scale_of(monitor.millimetres, &mode));
            let monitor = name.clone();
            wanted.push((Wanted { monitor, mode }, scale));
        }
        if wanted.is_empty() {
            return;
        }
        // When not all fits, the last ones stay dark: those that the user names come first, in the user's order.
        wanted.sort_by_key(|(wanted, _)| self.outputs.place_in_settings(&wanted.monitor));
        let asked = wanted.iter().map(|(wanted, _)| wanted.clone()).collect();
        let are_off = self.outputs.iter();
        let are_off = are_off.filter(|output| self.outputs.settings_of(&output.name).off);
        let leaving: Vec<OutputId> = are_off.map(|output| output.id).collect();
        let fitting = self.outputs.backend.fitting(asked, &leaving);
        if !fitting.is_empty() {
            for id in leaving {
                if let Some(index) = self.output_index(id) {
                    self.drop_output(index);
                }
            }
        }
        for fits in fitting {
            let mut all = wanted.iter();
            let Some((asked, scale)) = all.find(|(wanted, _)| wanted.monitor == fits.monitor)
            else {
                continue;
            };
            let mode = OutputMode::of_monitor(fits.mode, *scale);
            let opened = self.add_screen(mode, |backend, id, now| backend.open_on(id, &fits, now));
            match opened {
                Ok(id) => {
                    tracing::info!(
                        output = id.0,
                        monitor = fits.monitor,
                        width = mode.width(),
                        height = mode.height(),
                        millihertz = mode.refresh_millihertz(),
                        scale = mode.scale().get(),
                        "a monitor is lit"
                    );
                    if let Some(index) = self.output_index(id) {
                        self.outputs[index].slowed_from =
                            (fits.mode != asked.mode).then_some(asked.mode);
                    }
                }
                Err(why) => {
                    tracing::error!(monitor = fits.monitor, %why, "a monitor is left dark");
                }
            }
        }
    }

    /// Drives each monitor that the display refuses, as it is asked, at what it takes instead. Those that it takes at
    /// nothing are given: while nothing else is lit, they keep their outputs, and their frames go on being
    /// [tried](../../../docs/rules/frames-that-fail.md).
    fn slow_down_the_dark(&mut self, plugged: &[Monitor]) -> Vec<OutputId> {
        let mut dark: Vec<(OutputId, Wanted)> = Vec::new();
        for output in self.outputs.iter().filter(|it| it.screen.is_dark()) {
            // One that left says so itself.
            let found = plugged.iter().find(|it| it.identity.name == output.name);
            let Some(monitor) = found else {
                continue;
            };
            let now = output.mode.screen();
            let mode = if monitor.modes.contains(&now) {
                Some(now)
            } else {
                mode_of(monitor, &self.outputs.settings_of(&output.name))
            };
            let monitor = output.name.clone();
            dark.extend(mode.map(|mode| (output.id, Wanted { monitor, mode })));
        }
        if dark.is_empty() {
            return Vec::new();
        }
        let wanted = dark.iter().map(|(_, wanted)| wanted.clone()).collect();
        let fitting = self.outputs.backend.fitting(wanted, &[]);
        let mut beyond_help = Vec::new();
        for (id, Wanted { monitor, .. }) in dark {
            let Some(index) = self.output_index(id) else {
                continue;
            };
            let output = &mut self.outputs[index];
            // What it showed last is not on it any more.
            output.target.draw_whole();
            let own = output.mode;
            let fits = fitting.iter().find(|fits| fits.monitor == monitor);
            if let Some(fits) = fits.filter(|fits| fits.mode != own.screen()) {
                let slower = own.at(fits.mode);
                tracing::warn!(
                    output = id.0,
                    monitor,
                    millihertz = slower.refresh_millihertz(),
                    "a monitor is refused as it was driven: it gets what the display takes"
                );
                let before = output.slowed_from.unwrap_or(own.screen());
                match self.configure_output(id, slower) {
                    Ok(()) => {
                        self.outputs[index].slowed_from = Some(before);
                        continue;
                    }
                    Err(why) => {
                        tracing::error!(output = id.0, monitor, %why, "a monitor stays dark");
                    }
                }
            }
            if fits.is_none() {
                beyond_help.push(id);
            }
            // Its next frame may light it all the same.
            if !self.is_tried(index) {
                self.draw_again_later(index);
            }
        }
        beyond_help.retain(|id| {
            let output = self.outputs.iter().find(|output| output.id == *id);
            output.is_some_and(|output| output.screen.is_dark())
        });
        beyond_help
    }

    /// A monitor left: those that were slowed to leave it room get their rates back, if there is room now.
    fn speed_up_the_slowed(&mut self) {
        let slowed = self.outputs.iter();
        let slowed = slowed.filter_map(|output| Some((output.id, output.slowed_from?)));
        let mut slowed: Vec<(OutputId, Mode)> = slowed.collect();
        slowed.sort_by_key(|(id, _)| {
            let output = self.outputs.iter().find(|output| output.id == *id);
            output.map(|output| self.outputs.place_in_settings(&output.name))
        });
        for (id, before) in slowed {
            let Some(index) = self.output_index(id) else {
                continue;
            };
            let faster = self.outputs[index].mode.at(before);
            match self.configure_output(id, faster) {
                Ok(()) => tracing::info!(output = id.0, "a monitor gets its rate back"),
                // Still too much for the display.
                Err(why) => tracing::debug!(output = id.0, %why, "a monitor stays slowed"),
            }
        }
    }

    /// Has each output that is dark, or whose frames failed, drawn now: what was refused before may be taken.
    fn try_the_failing_anew(&mut self) {
        for index in 0..self.outputs.len() {
            if self.outputs[index].screen.is_dark() || self.has_failed(index) {
                // One lost still has its next frame's fate asked of the screen.
                let lost = &mut self.outputs[index].tries.lost;
                *lost = (*lost).min(1);
                self.screen_is_back(index);
            }
        }
    }

    /// Puts each output where the user wants its monitor, and the others side by side, to the right of all of those, in the
    /// order they came. Two that the user puts one over the other cannot both be there: the second counts as having no place.
    fn place_monitors(&mut self) {
        let mut asked: Vec<(OutputId, Option<Point>)> = Vec::new();
        for output in &self.outputs {
            let position = self.outputs.settings_of(&output.name).position;
            let position = position.map(|(x, y)| Point {
                x: x.into(),
                y: y.into(),
            });
            asked.push((output.id, position));
        }
        let place = |id| {
            let found = self.outputs.iter().find(|output| output.id == id);
            found.map(|output| self.outputs.place_in_settings(&output.name))
        };
        asked.sort_by_key(|(id, position)| match position {
            Some(_) => (0, place(*id)),
            None => (1, None),
        });
        let (mut placed, mut has_moved) = (Vec::<Rect>::new(), false);
        for (id, position) in asked {
            let Ok(before) = self.layout.output_rect(id) else {
                continue;
            };
            let is_free = |at: &Point| {
                let there = Rect::new(at.x, at.y, before.w, before.h);
                !placed.iter().any(|other| other.overlaps(&there))
            };
            if position.is_some_and(|at| !is_free(&at)) {
                tracing::warn!(
                    output = id.0,
                    "a monitor is placed over another: it goes on the right"
                );
            }
            let right = placed.iter().map(Rect::right).reduce(f64::max);
            let beside = Point {
                x: right.unwrap_or(0.0),
                y: 0.0,
            };
            let at = position.filter(is_free).unwrap_or(beside);
            if let Err(why) = self.layout.move_output(id, at) {
                tracing::error!(output = id.0, ?why, "a monitor is not placed");
            }
            let after = self.layout.output_rect(id).unwrap_or(before);
            has_moved |= after != before;
            placed.push(after);
        }
        if has_moved {
            self.move_outputs_to_their_places();
            self.mark_layout_changed(Change::Animated);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yuna_output::Identity;

    fn mode(width: u32, height: u32, rate: f64) -> Mode {
        Mode::new(width, height, rate).expect("a mode")
    }

    /// Real monitors, by their sizes in millimetres.
    #[test]
    fn a_scale_is_found_from_a_monitors_size() {
        let monitors = [
            ("32\" 4K", (697, 392), (3840, 2160), 1.5),
            ("27\" 4K", (597, 336), (3840, 2160), 1.75),
            ("27\" 1440p", (597, 336), (2560, 1440), 1.0),
            ("24\" 1080p", (531, 299), (1920, 1080), 1.0),
            ("32\" 1440p", (697, 392), (2560, 1440), 1.0),
            ("65\" 4K television", (1428, 804), (3840, 2160), 1.0),
            ("15.6\" 1080p laptop", (344, 194), (1920, 1080), 1.0),
            ("14\" 1200p laptop", (302, 189), (1920, 1200), 1.25),
            ("13.5\" 3:2 laptop", (285, 190), (2256, 1504), 1.5),
            ("14\" 2880 x 1800 laptop", (302, 189), (2880, 1800), 1.75),
            ("no size", (0, 0), (3840, 2160), 1.0),
            ("a ratio for a size", (16, 9), (3840, 2160), 1.0),
            ("one side alone", (697, 0), (3840, 2160), 1.5),
        ];
        for (name, millimetres, (width, height), scale) in monitors {
            let found = scale_of(millimetres, &mode(width, height, 60.0));
            assert_eq!(found.get(), scale, "{name}");
        }
    }

    #[test]
    fn a_mode_asked_is_the_nearest_that_the_monitor_has() {
        let monitor = Monitor {
            identity: Identity {
                name: "DP-1".to_owned(),
                make: String::new(),
                model: String::new(),
                serial: String::new(),
            },
            modes: vec![
                mode(3840, 2160, 60.0),
                mode(3840, 2160, 239.99),
                mode(3840, 2160, 120.0),
                mode(1920, 1080, 480.0),
            ],
            millimetres: (697, 392),
        };
        let asked = |asked: Option<(u32, u32, Option<f64>)>| {
            let settings = MonitorSettings {
                mode: asked.map(|(width, height, rate)| MonitorMode {
                    width,
                    height,
                    rate,
                }),
                ..MonitorSettings::default()
            };
            mode_of(&monitor, &settings).expect("it has modes")
        };
        assert_eq!(asked(None), mode(3840, 2160, 60.0), "the one it prefers");
        let fastest = asked(Some((3840, 2160, None)));
        assert_eq!(fastest, mode(3840, 2160, 239.99));
        assert_eq!(asked(Some((3840, 2160, Some(240.0)))), fastest);
        let near = asked(Some((3840, 2160, Some(100.0))));
        assert_eq!(near, mode(3840, 2160, 120.0));
        let other_size = asked(Some((2560, 1440, Some(240.0))));
        assert_eq!(other_size, mode(3840, 2160, 60.0));
    }
}
