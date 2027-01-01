//! The popups of layer surfaces: a bar's menu, a wallpaper's.

use wayland_client::protocol::wl_surface::WlSurface;
use wayland_protocols::xdg::shell::client::xdg_popup::XdgPopup;
use wayland_protocols::xdg::shell::client::xdg_positioner::{
    Anchor as MenuAnchor, ConstraintAdjustment, Gravity, XdgPositioner,
};
use wayland_protocols::xdg::shell::client::xdg_surface::XdgSurface;

use super::*;

/// The size of the menus.
const SIZE: (i32, i32) = (100, 200);
/// What is done to a menu for it to fit, but in the story of one that does not.
const FITS: ConstraintAdjustment = ConstraintAdjustment::SlideX.union(ConstraintAdjustment::FlipY);
const NO_KEYBOARD: KeyboardInteractivity = KeyboardInteractivity::None;

pub(super) struct Menu {
    surface: WlSurface,
    role: XdgSurface,
    popup: XdgPopup,
}

impl LayerClient {
    /// Makes a menu that has no parent yet, below the middle of a rectangle of its parent to be, `adjustment`
    /// saying what may be done for it to fit.
    fn make_menu(&self, of: (i32, i32, i32, i32), adjustment: ConstraintAdjustment) -> Menu {
        self.make_menu_that(of, adjustment, |_| ())
    }

    /// As [`LayerClient::make_menu`], its positioner asked `more`.
    fn make_menu_that(
        &self,
        (x, y, width, height): (i32, i32, i32, i32),
        adjustment: ConstraintAdjustment,
        more: impl FnOnce(&XdgPositioner),
    ) -> Menu {
        let handle = self.queue.handle();
        let shell = self.state.xdg_wm_base.as_ref().expect("xdg_wm_base");
        let positioner = shell.create_positioner(&handle, ());
        positioner.set_size(SIZE.0, SIZE.1);
        positioner.set_anchor_rect(x, y, width, height);
        positioner.set_anchor(MenuAnchor::Bottom);
        positioner.set_gravity(Gravity::Bottom);
        positioner.set_constraint_adjustment(adjustment);
        more(&positioner);
        let compositor = self.state.compositor.as_ref().expect("wl_compositor");
        let surface = compositor.create_surface(&handle, ());
        let role = shell.get_xdg_surface(&surface, &handle, ());
        let popup = role.get_popup(None, &positioner, &handle, ());
        positioner.destroy();
        Menu {
            surface,
            role,
            popup,
        }
    }

    /// Asks a menu of the layer surface `index`, with a grab if it answers the press `grab`.
    pub(super) fn ask_menu(
        &self,
        (index, of): (usize, (i32, i32, i32, i32)),
        grab: Option<u32>,
    ) -> Menu {
        let menu = self.make_menu(of, FITS);
        let layer_surface = &self.state.surfaces[index].layer_surface;
        layer_surface.get_popup(&menu.popup);
        if let Some(serial) = grab {
            let seat = self.state.seat.as_ref().expect("wl_seat");
            menu.popup.grab(seat, serial);
        }
        menu.surface.commit();
        menu
    }

    /// Draws the random steps' menu, if a configure came for it.
    pub(super) fn draw_menu(&mut self) {
        let configured = self.state.window_serial.take();
        if let (Some(menu), Some(serial)) = (&self.menu, configured) {
            self.draw(menu, serial);
        }
    }

    fn draw(&self, menu: &Menu, configured: u32) {
        menu.role.ack_configure(configured);
        let buffer = self.buffer(SIZE.0, SIZE.1, MAGENTA);
        menu.surface.attach(Some(&buffer), 0, 0);
        menu.surface.damage_buffer(0, 0, SIZE.0, SIZE.1);
        menu.surface.commit();
    }

    /// Shows a menu that [`LayerClient::ask_menu`] asks.
    fn show_menu(
        &mut self,
        compositor: &mut Compositor,
        of: (usize, (i32, i32, i32, i32)),
        grab: Option<u32>,
    ) -> Menu {
        let menu = self.ask_menu(of, grab);
        self.show_asked(compositor, &menu);
        menu
    }

    /// Shows `menu`, once its client is told where.
    fn show_asked(&mut self, compositor: &mut Compositor, menu: &Menu) {
        self.roundtrip(compositor);
        let configured = self.state.window_serial.take();
        self.draw(menu, configured.expect("a configure"));
        self.roundtrip(compositor);
        settle(compositor);
        self.roundtrip(compositor);
    }

    /// Presses and lets go the button at `at`: the serial of its press.
    fn press_at(&mut self, compositor: &mut Compositor, output: OutputId, at: (f64, f64)) -> u32 {
        move_to(compositor, output, at);
        let press = |compositor: &mut Compositor, pressed| {
            let done = compositor.pointer_button(BUTTON_LEFT, pressed);
            done.expect("the button moves");
        };
        press(compositor, true);
        self.roundtrip(compositor);
        let serial = self.state.button_serial;
        press(compositor, false);
        self.roundtrip(compositor);
        serial
    }
}

/// A press on a bar that takes no keyboard opens its menu: it shows below its button, over the window,
/// takes the pointer and the keys, and a click elsewhere closes it and gives the window its keyboard back.
#[test]
fn a_bars_menu_has_the_keyboard_until_a_click_elsewhere() {
    let (mut compositor, output) = agents_output(full_hd());
    let mut app = Client::connect(&mut compositor);
    app.bind_keyboard(&mut compositor);
    let window = show_window(&mut compositor, &mut app, RED);
    let mut shell = LayerClient::connect(&mut compositor);
    shell.bind_seat_devices(&mut compositor);
    let bar = (Layer::Top, TOP_LEFT, (400, 40));
    let bar = show_layer(&mut compositor, &mut shell, bar, NO_KEYBOARD, GREEN);
    let pressed = shell.press_at(&mut compositor, output, (75.0, 20.0));

    let button = (50, 0, 50, 40);
    let menu = shell.show_menu(&mut compositor, (bar, button), Some(pressed));
    assert_eq!(shell.state.popup_configures, [(25, 40, 100, 200)]);
    assert_eq!(pixel_at(&mut compositor, output, 75, 100), MAGENTA);
    app.roundtrip(&mut compositor);
    assert_eq!(app.keyboard_focus().surface, None);
    assert_eq!(shell.state.keyboard_surface.as_ref(), Some(&menu.surface));
    compositor.key("a", true).expect("press");
    compositor.key("a", false).expect("release");
    move_to(&mut compositor, output, (75.0, 100.0));
    shell.roundtrip(&mut compositor);
    assert_eq!(shell.state.keys_pressed, [KEY_A]);
    assert_eq!(shell.state.pointer_surface.as_ref(), Some(&menu.surface));
    compositor.check_popups_and_keyboard().expect("they agree");

    click(&mut compositor, output, (900.0, 500.0));
    settle(&mut compositor);
    shell.roundtrip(&mut compositor);
    app.roundtrip(&mut compositor);
    assert_eq!(shell.state.popup_done_count, 1);
    assert_eq!(shell.state.keyboard_surface, None);
    assert_eq!(
        app.keyboard_focus().surface.as_ref(),
        Some(&app.window(window).surface)
    );
    assert_eq!(pixel_at(&mut compositor, output, 75, 100), RED);
    compositor.check_popups_and_keyboard().expect("they agree");
}

/// A bar's menu is kept within the output: that of a bar at the bottom opens upwards.
#[test]
fn a_bars_menu_is_kept_within_its_output() {
    let (mut compositor, output) = agents_output(full_hd());
    let mut shell = LayerClient::connect(&mut compositor);
    let corner = Anchor::Bottom | Anchor::Right;
    let bar = (Layer::Top, corner, (400, 40));
    let bar = show_layer(&mut compositor, &mut shell, bar, NO_KEYBOARD, GREEN);
    shell.show_menu(&mut compositor, (bar, (380, 0, 20, 40)), None);
    assert_eq!(shell.state.popup_configures, [(300, -200, 100, 200)]);
    assert_eq!(pixel_at(&mut compositor, output, 1900, 1000), MAGENTA);
}

/// On an output beside the first and at another scale, a bar that moves takes its menu with it, for the
/// picture and for the pointer; the menu is called back for its frames.
#[test]
fn a_bar_that_moves_takes_its_menu_with_it() {
    let (mut compositor, _) = agents_output(full_hd());
    let beside = OutputMode::new(1920, 1080, 60.0, 1.5).expect("a mode");
    let output = compositor.add_output(beside).expect("the output fits");
    settle(&mut compositor);
    let mut shell = LayerClient::connect(&mut compositor);
    shell.bind_seat_devices(&mut compositor);
    let bar = shell.create_layer_surface(Layer::Top, Some(1), "bar");
    set_layer(&shell, bar, (TOP_LEFT, (400, 40)), NO_KEYBOARD);
    shell.state.surfaces[bar].surface.commit();
    shell.roundtrip(&mut compositor);
    shell.ack_last(bar);
    shell.attach(bar, 400, 40, GREEN);
    shell.state.surfaces[bar].surface.commit();
    shell.roundtrip(&mut compositor);
    let empty = pixel_at(&mut compositor, output, 1200, 900);
    let menu = shell.show_menu(&mut compositor, (bar, (0, 0, 100, 40)), None);

    let shows_at = |compositor: &mut Compositor, shell: &mut LayerClient, x: f64, y: f64| {
        settle(compositor);
        // At the menu's corners, just inside then just outside.
        let inside = [(x + 1.0, y + 1.0), (x + 99.0, y + 199.0)];
        let outside = [(x - 2.0, y + 100.0), (x + 50.0, y + 202.0)];
        let places = inside.map(|at| (at, true)).into_iter();
        for ((x, y), is_in) in places.chain(outside.map(|at| (at, false))) {
            if x < 0.0 {
                continue;
            }
            let (px, py) = ((x * 1.5) as u32, (y * 1.5) as u32);
            let shown = pixel_at(compositor, output, px, py);
            assert_eq!(shown, if is_in { MAGENTA } else { empty }, "{x}, {y}");
            move_to(compositor, output, (x, y));
            shell.roundtrip(compositor);
            let under = shell.state.pointer_surface.as_ref();
            assert_eq!(under == Some(&menu.surface), is_in, "{x}, {y}");
        }
    };
    shows_at(&mut compositor, &mut shell, 0.0, 40.0);
    let record = &shell.state.surfaces[bar];
    record.layer_surface.set_margin(300, 0, 0, 500);
    record.surface.commit();
    shell.roundtrip(&mut compositor);
    shows_at(&mut compositor, &mut shell, 500.0, 340.0);

    let handle = shell.queue.handle();
    let called_back = shell.state.called_back;
    menu.surface.frame(&handle, OfAFrame);
    let presentation = shell.state.presentation.as_ref().expect("wp_presentation");
    presentation.feedback(&menu.surface, &handle, ());
    menu.surface.damage_buffer(0, 0, SIZE.0, SIZE.1);
    menu.surface.commit();
    shell.roundtrip(&mut compositor);
    settle(&mut compositor);
    shell.roundtrip(&mut compositor);
    assert_eq!(shell.state.called_back, called_back + 1);
    assert_eq!(shell.state.shown, [true]);
}

/// A bar moves against the right edge of its output, its reactive menu open: the menu is told once where it fits
/// there, and nothing more as the bar commits again without moving.
#[test]
fn a_bars_reactive_menu_is_placed_again_as_the_bar_moves() {
    let (mut compositor, output) = agents_output(full_hd());
    let mut shell = LayerClient::connect(&mut compositor);
    shell.bind_seat_devices(&mut compositor);
    let bar = (Layer::Top, TOP_LEFT, (400, 40));
    let bar = show_layer(&mut compositor, &mut shell, bar, NO_KEYBOARD, GREEN);
    let menu = shell.make_menu_that((0, 0, 100, 40), FITS, XdgPositioner::set_reactive);
    shell.state.surfaces[bar]
        .layer_surface
        .get_popup(&menu.popup);
    menu.surface.commit();
    shell.show_asked(&mut compositor, &menu);
    assert_eq!(pixel_at(&mut compositor, output, 50, 100), MAGENTA);
    assert_eq!(shell.state.window_serial, None);

    let record = &shell.state.surfaces[bar];
    record.layer_surface.set_margin(0, 0, 0, 1850);
    record.surface.commit();
    // From 1,850 to 1,950, but for the edge at 1,920: from 1,820.
    shell.show_asked(&mut compositor, &menu);
    assert_eq!(pixel_at(&mut compositor, output, 1821, 100), MAGENTA);
    shell.state.surfaces[bar].surface.commit();
    shell.roundtrip(&mut compositor);
    settle(&mut compositor);
    shell.roundtrip(&mut compositor);
    assert_eq!(shell.state.window_serial, None);
}

/// The menu of a bar that goes past the edge of its output shows on the one beside, where the pointer finds
/// it, and goes with the bar.
#[test]
fn a_bars_menu_past_the_edge_takes_the_pointer_on_the_output_beside() {
    let (mut compositor, output) = agents_output(full_hd());
    let beside = compositor.add_output(full_hd()).expect("the output fits");
    let mut shell = LayerClient::connect(&mut compositor);
    shell.bind_seat_devices(&mut compositor);
    let bar = (Layer::Top, TOP_LEFT, (1920, 40));
    let bar = show_layer(&mut compositor, &mut shell, bar, NO_KEYBOARD, GREEN);
    let empty = pixel_at(&mut compositor, beside, 10, 100);
    // Below (1880, 0), 40 wide: from 1850 to 1950, 30 of it past the edge.
    let menu = shell.make_menu((1880, 0, 40, 40), ConstraintAdjustment::empty());
    let layer_surface = &shell.state.surfaces[bar].layer_surface;
    layer_surface.get_popup(&menu.popup);
    menu.surface.commit();
    shell.show_asked(&mut compositor, &menu);
    assert_eq!(pixel_at(&mut compositor, output, 1919, 100), MAGENTA);
    for (x, is_in) in [(29, true), (30, false)] {
        let shown = pixel_at(&mut compositor, beside, x, 100);
        assert_eq!(shown, if is_in { MAGENTA } else { empty }, "{x}");
        move_to(&mut compositor, beside, (f64::from(x) + 0.5, 100.0));
        shell.roundtrip(&mut compositor);
        let under = shell.state.pointer_surface.as_ref();
        assert_eq!(under == Some(&menu.surface), is_in, "{x}");
    }

    shell.state.surfaces[bar].layer_surface.destroy();
    shell.roundtrip(&mut compositor);
    settle(&mut compositor);
    assert_eq!(pixel_at(&mut compositor, beside, 10, 100), empty);
}

/// The output beside goes: the menu of a bar that shows there leaves it, and comes to it no more as the bar's menus are
/// placed again, though a part of it that reached further went just before.
#[test]
fn a_bars_menu_leaves_the_output_beside_that_is_removed() {
    let (mut compositor, _) = agents_output(full_hd());
    let beside = compositor.add_output(full_hd()).expect("the output fits");
    let mut shell = LayerClient::connect(&mut compositor);
    let bar = (Layer::Top, TOP_LEFT, (1920, 40));
    let bar = show_layer(&mut compositor, &mut shell, bar, NO_KEYBOARD, GREEN);
    let menu = shell.make_menu((1880, 0, 40, 40), ConstraintAdjustment::empty());
    let layer_surface = &shell.state.surfaces[bar].layer_surface;
    layer_surface.get_popup(&menu.popup);
    let handle = shell.queue.handle();
    let globals = shell.state.compositor.as_ref().expect("wl_compositor");
    let part = globals.create_surface(&handle, ());
    let subcompositor = shell.state.subcompositor.as_ref();
    let subcompositor = subcompositor.expect("wl_subcompositor");
    let role = subcompositor.get_subsurface(&part, &menu.surface, &handle, ());
    role.set_position(90, 0);
    part.attach(Some(&shell.buffer(50, 50, YELLOW)), 0, 0);
    part.damage_buffer(0, 0, 50, 50);
    part.commit();
    menu.surface.commit();
    shell.show_asked(&mut compositor, &menu);
    let on = |shell: &LayerClient| shell.state.entered - shell.state.left;
    assert_eq!(
        on(&shell),
        5,
        "the bar on one, the menu and its part on two"
    );

    role.destroy();
    shell.roundtrip(&mut compositor);
    compositor.remove_output(beside).expect("the output goes");
    shell.roundtrip(&mut compositor);
    settle(&mut compositor);
    shell.roundtrip(&mut compositor);
    assert_eq!(on(&shell), 2, "the bar and its menu on the first alone");
}

/// A menu that its program closes, with the keyboard, gives it back to the window that had it.
#[test]
fn a_bars_menu_closed_by_its_program_gives_the_keyboard_back() {
    let (mut compositor, output) = agents_output(full_hd());
    let mut app = Client::connect(&mut compositor);
    app.bind_keyboard(&mut compositor);
    let window = show_window(&mut compositor, &mut app, RED);
    let mut shell = LayerClient::connect(&mut compositor);
    shell.bind_seat_devices(&mut compositor);
    let bar = (Layer::Top, TOP_LEFT, (400, 40));
    let bar = show_layer(&mut compositor, &mut shell, bar, NO_KEYBOARD, GREEN);
    let pressed = shell.press_at(&mut compositor, output, (75.0, 20.0));
    let menu = shell.show_menu(&mut compositor, (bar, (50, 0, 50, 40)), Some(pressed));
    assert_eq!(shell.state.keyboard_surface.as_ref(), Some(&menu.surface));
    menu.popup.destroy();
    menu.role.destroy();
    menu.surface.destroy();
    shell.roundtrip(&mut compositor);
    app.roundtrip(&mut compositor);
    assert_eq!(shell.state.popup_done_count, 0);
    assert_eq!(
        app.keyboard_focus().surface.as_ref(),
        Some(&app.window(window).surface)
    );
}

/// A bar's menu that goes while the session is locked has nothing drawn: it did not show.
#[test]
fn a_bars_menu_closed_under_the_sessions_lock_draws_nothing() {
    let (mut compositor, _) = agents_output(full_hd());
    let mut shell = LayerClient::connect(&mut compositor);
    let bar = (Layer::Top, TOP_LEFT, (400, 40));
    let bar = show_layer(&mut compositor, &mut shell, bar, NO_KEYBOARD, GREEN);
    let menu = shell.show_menu(&mut compositor, (bar, (50, 0, 50, 40)), None);
    let mut locker = Locker::connect(&mut compositor);
    let lock = locker.lock();
    let covering = locker.add_surface(lock, "HEADLESS-1");
    locker.roundtrip(&mut compositor);
    locker.show(covering, 0xFF_00_00_00);
    locker.roundtrip(&mut compositor);
    settle(&mut compositor);
    settle(&mut compositor);
    assert_eq!(compositor.next_deadline(), None);
    menu.popup.destroy();
    shell.roundtrip(&mut compositor);
    assert_eq!(compositor.next_deadline(), None);
    compositor.check_popups_and_keyboard().expect("they agree");
}

/// A menu of the wallpaper, which the windows cover, shows over them, else it would open unseen; and under
/// a bar. The pointer finds it as it shows.
#[test]
fn a_wallpapers_menu_shows_over_the_windows() {
    let (mut compositor, output) = agents_output(full_hd());
    let mut app = Client::connect(&mut compositor);
    show_window(&mut compositor, &mut app, RED);
    let mut shell = LayerClient::connect(&mut compositor);
    shell.bind_seat_devices(&mut compositor);
    let wallpaper = (Layer::Background, EVERY_EDGE, (0, 0));
    let wallpaper = show_layer(&mut compositor, &mut shell, wallpaper, NO_KEYBOARD, CYAN);
    let panel = (Layer::Top, TOP_LEFT, (400, 40));
    show_layer(&mut compositor, &mut shell, panel, NO_KEYBOARD, GREEN);
    let menu = shell.show_menu(&mut compositor, (wallpaper, (100, 10, 10, 10)), None);
    assert_eq!(pixel_at(&mut compositor, output, 100, 30), GREEN);
    assert_eq!(pixel_at(&mut compositor, output, 100, 100), MAGENTA);
    assert_eq!(pixel_at(&mut compositor, output, 400, 100), RED);
    move_to(&mut compositor, output, (100.0, 100.0));
    shell.roundtrip(&mut compositor);
    assert_eq!(shell.state.pointer_surface.as_ref(), Some(&menu.surface));
}

/// A layer surface's menu does not outlive what shows it: its surface unmapped or destroyed, a fullscreen
/// window over it. That of an `Overlay` surface, which a fullscreen window does not hide,
/// stays.
#[test]
fn a_menu_goes_with_the_layer_surface_it_is_on() {
    let (mut compositor, output) = agents_output(full_hd());
    let mut app = Client::connect(&mut compositor);
    let window = show_window(&mut compositor, &mut app, RED);
    let button = (0, 0, 100, 40);
    let mut shell = LayerClient::connect(&mut compositor);
    let bar = (Layer::Top, TOP_LEFT, (400, 40));
    let show_bar = |compositor: &mut Compositor, shell: &mut LayerClient| {
        let bar = show_layer(compositor, shell, bar, NO_KEYBOARD, GREEN);
        shell.show_menu(compositor, (bar, button), None);
        assert_eq!(pixel_at(compositor, output, 50, 100), MAGENTA);
        bar
    };
    let mut done = 0;
    let mut is_dismissed = |compositor: &mut Compositor, shell: &mut LayerClient| {
        settle(compositor);
        shell.roundtrip(compositor);
        done += 1;
        assert_eq!(shell.state.popup_done_count, done);
        compositor.check_popups_and_keyboard().expect("they agree");
    };

    let is_dismissed_of = |compositor: &Compositor, client: &LayerClient| {
        assert_eq!(client.state.popup_done_count, 1);
        compositor.check_popups_and_keyboard().expect("they agree");
    };

    let unmapped = show_bar(&mut compositor, &mut shell);
    let surface = &shell.state.surfaces[unmapped].surface;
    surface.attach(None, 0, 0);
    surface.commit();
    shell.roundtrip(&mut compositor);
    is_dismissed(&mut compositor, &mut shell);
    assert_eq!(pixel_at(&mut compositor, output, 50, 100), RED);

    let destroyed = show_bar(&mut compositor, &mut shell);
    shell.state.surfaces[destroyed].layer_surface.destroy();
    shell.roundtrip(&mut compositor);
    is_dismissed(&mut compositor, &mut shell);

    let hidden = show_bar(&mut compositor, &mut shell);
    let mut above = LayerClient::connect(&mut compositor);
    let corner = Anchor::Top | Anchor::Right;
    let overlay = (Layer::Overlay, corner, (400, 40));
    let overlay = show_layer(&mut compositor, &mut above, overlay, NO_KEYBOARD, GREEN);
    above.show_menu(&mut compositor, (overlay, button), None);
    let window = (window, WindowId(1));
    show_fullscreen(&mut compositor, &mut app, window, (1920, 1080), BLUE);
    is_dismissed(&mut compositor, &mut shell);
    assert_eq!(pixel_at(&mut compositor, output, 50, 100), BLUE);
    assert_eq!(pixel_at(&mut compositor, output, 1570, 100), MAGENTA);
    // One that opens there meanwhile is dismissed at once.
    let menu = shell.make_menu(button, FITS);
    let layer_surface = &shell.state.surfaces[hidden].layer_surface;
    layer_surface.get_popup(&menu.popup);
    menu.surface.commit();
    shell.roundtrip(&mut compositor);
    is_dismissed(&mut compositor, &mut shell);

    above.roundtrip(&mut compositor);
    assert_eq!(above.state.popup_done_count, 0);

    // It goes under the fullscreen window, and its menu goes.
    let record = &above.state.surfaces[overlay];
    record.layer_surface.set_layer(Layer::Top);
    record.surface.commit();
    above.roundtrip(&mut compositor);
    is_dismissed_of(&compositor, &above);
}

/// A popup made without a parent, which no protocol then gives one, is its client's error at its first
/// commit.
#[test]
fn a_popup_that_nothing_gives_a_parent_is_an_error() {
    let (mut compositor, _) = agents_output(full_hd());
    let mut shell = LayerClient::connect(&mut compositor);
    let menu = shell.make_menu((0, 0, 1, 1), FITS);
    shell.roundtrip(&mut compositor);
    menu.surface.commit();
    let ended = shell.try_roundtrip(&mut compositor);
    let error = ProtocolError {
        interface: "xdg_surface".to_owned(),
        code: 1,
    };
    assert_eq!(ended, Err(error));
}
