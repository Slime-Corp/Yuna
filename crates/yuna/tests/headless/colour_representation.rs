//! `color-representation-v1`: what a client says of how its videos are coded, and what is drawn of it.

use wayland_client::protocol::wl_surface::WlSurface;
use wayland_protocols::wp::color_representation::v1::client::wp_color_representation_surface_v1::{
    AlphaMode, ChromaLocation, Coefficients, Error, Range, WpColorRepresentationSurfaceV1,
};
use yuna_core::Compositor;
use yuna_types::PixelRect;

use crate::client::{Client, Offered, ProtocolError};
use crate::dmabuf::{GREEN_CHROMA, is_green, offers_linear_argb8888, show, video_of};
use crate::{
    BLUE, OUTPUT, RED, assert_rests, manual_compositor, open_and_commit, run_armed_deadlines,
};

const SURFACE: &str = "wp_color_representation_surface_v1";

/// Those of KWin, which programs are tried against.
#[test]
fn a_client_is_told_the_codings_that_it_may_say() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    client.bind_colour_representation();
    client.roundtrip(&mut compositor);
    let pair = |coefficients: Coefficients, range: Range| {
        Offered::CoefficientsAndRange(coefficients.into(), range.into())
    };
    assert_eq!(
        client.state.codings_offered,
        [
            Offered::AlphaMode(0),
            pair(Coefficients::Identity, Range::Full),
            pair(Coefficients::Bt601, Range::Limited),
            pair(Coefficients::Bt601, Range::Full),
            pair(Coefficients::Bt709, Range::Limited),
            pair(Coefficients::Bt709, Range::Full),
            pair(Coefficients::Bt2020, Range::Limited),
            pair(Coefficients::Bt2020, Range::Full),
            Offered::Done,
        ]
    );
}

/// A window whose client says that its video is JPEG's shows other colours of the same codes, all of them,
/// from its next commit on, though that one attaches and damages nothing; and the first ones again once
/// the client says nothing more.
#[test]
fn a_video_is_drawn_as_its_client_says_that_it_is_coded() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    if !offers_linear_argb8888(&compositor, &client) {
        return;
    }
    let window = client.open_window(&mut compositor);
    client.ack(window);
    let video = video_of(&mut client, GREEN_CHROMA);
    show(&mut compositor, &mut client, window, &video);
    assert!(shows(&mut compositor, is_green));

    let surface = client.state.windows[window].surface.clone();
    let manager = client.bind_colour_representation();
    let said = client.colour_representation_of(&manager, &surface);
    said.set_coefficients_and_range(Coefficients::Bt601, Range::Full);
    client.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    assert!(shows(&mut compositor, is_green), "before any commit");
    client.commit(window);
    client.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    assert!(shows(&mut compositor, is_jpegs));

    said.destroy();
    client.commit(window);
    client.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    assert!(shows(&mut compositor, is_green));
    assert_rests(&mut compositor);
}

/// Whether `pixel` is that of [`video_of`]'s codes read as JPEG's: luma 173, Cb 42 and Cr 26 make red 30,
/// green past the last, blue 21.
pub(crate) fn is_jpegs(pixel: &[u8]) -> bool {
    let near = |(drawn, expected): (&u8, u8)| drawn.abs_diff(expected) <= 2;
    pixel.iter().zip([30, 255, 21, 255]).all(near)
}

/// What is said holds for the surface, not for a buffer: from before the first one, and once its window was
/// unmapped and mapped again. An object made in the commit that another left says all anew.
#[test]
fn what_is_said_outlives_the_buffers_and_not_its_object() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    if !offers_linear_argb8888(&compositor, &client) {
        return;
    }
    let window = client.open_window(&mut compositor);
    client.ack(window);
    let surface = client.window(window).surface.clone();
    let manager = client.bind_colour_representation();
    let said = client.colour_representation_of(&manager, &surface);
    said.set_coefficients_and_range(Coefficients::Bt601, Range::Full);
    let video = video_of(&mut client, GREEN_CHROMA);
    show(&mut compositor, &mut client, window, &video);
    assert!(shows(&mut compositor, is_jpegs), "said before");

    client.unmap(window);
    client.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    client.commit(window);
    client.roundtrip(&mut compositor);
    client.ack(window);
    show(&mut compositor, &mut client, window, &video);
    assert!(shows(&mut compositor, is_jpegs), "mapped again");

    said.destroy();
    let said = client.colour_representation_of(&manager, &surface);
    said.set_chroma_location(ChromaLocation::Type2);
    client.commit(window);
    client.roundtrip(&mut compositor);
    run_armed_deadlines(&mut compositor);
    assert!(shows(&mut compositor, is_green), "another object");
}

/// A synchronised subsurface that shows colours is given a video, and its client says how that one is coded.
/// It may do so once the video waits for the window's commit, or as the window's commit took it already:
/// each time its own commit brings no buffer, and what shows is still the colours.
#[test]
fn a_video_that_waits_ends_no_client() {
    for is_taken_early in [false, true] {
        let mut compositor = manual_compositor();
        let mut client = Client::connect(&mut compositor);
        if !offers_linear_argb8888(&compositor, &client) {
            return;
        }
        let window = client.open_window(&mut compositor);
        client.ack(window);
        let video = video_of(&mut client, GREEN_CHROMA);
        // From here on, a video waits for no pipeline.
        show(&mut compositor, &mut client, window, &video);
        let subsurface = client.add_subsurface_at(window, (0, 0));
        client.commit(window);
        client.roundtrip(&mut compositor);
        let surface = client.subsurface(subsurface).surface.clone();
        client.subsurface(subsurface).role.set_sync();
        let manager = client.bind_colour_representation();
        let say = |client: &mut Client| {
            let said = client.colour_representation_of(&manager, &surface);
            said.set_coefficients_and_range(Coefficients::Bt601, Range::Full);
        };
        if is_taken_early {
            say(&mut client);
            surface.attach(Some(&video), 0, 0);
            client.commit(window);
        } else {
            surface.attach(Some(&video), 0, 0);
            surface.commit();
            say(&mut client);
        }
        surface.damage_buffer(0, 0, 256, 256);
        surface.commit();
        client.commit(window);
        client.roundtrip(&mut compositor);
        run_armed_deadlines(&mut compositor);
        client.roundtrip(&mut compositor);
        assert!(shows(&mut compositor, is_jpegs), "{is_taken_early}");
    }
}

/// Whether pixels at each end of the window [`video_of`] fills, and amid it, are each as `is_right` says.
fn shows(compositor: &mut Compositor, is_right: impl Fn(&[u8]) -> bool) -> bool {
    [(24, 24), (200, 200), (407, 407)].iter().all(|&(x, y)| {
        let pixel = compositor.read_pixels(OUTPUT, PixelRect::pixel(x, y));
        is_right(&pixel.expect("a pixel"))
    })
}

/// What a client gets wrong ends it alone: a value that is not offered, one that does not go with its
/// buffer's format, whether that came with this commit or before, and any request once its surface went.
#[test]
fn what_does_not_go_with_a_buffer_ends_its_client_alone() {
    type Story = fn(&mut Client, &WlSurface, &WpColorRepresentationSurfaceV1);
    let stories: [(Story, Error); 7] = [
        (
            |_, _, said| said.set_alpha_mode(AlphaMode::Straight),
            Error::AlphaMode,
        ),
        (
            |_, _, said| said.set_coefficients_and_range(Coefficients::Fcc, Range::Limited),
            Error::Coefficients,
        ),
        (
            |_, _, said| said.set_coefficients_and_range(Coefficients::Identity, Range::Limited),
            Error::Coefficients,
        ),
        (
            |client, surface, said| {
                client.attach_pixels_to(surface, 1, 1, &[RED]);
                said.set_coefficients_and_range(Coefficients::Bt709, Range::Limited);
                surface.commit();
            },
            Error::PixelFormat,
        ),
        (
            |client, surface, said| {
                client.attach_pixels_to(surface, 1, 1, &[RED]);
                surface.commit();
                said.set_chroma_location(ChromaLocation::Type0);
                surface.commit();
            },
            Error::PixelFormat,
        ),
        (
            |client, surface, said| {
                // With no buffer, anything goes.
                said.set_coefficients_and_range(Coefficients::Bt709, Range::Limited);
                surface.commit();
                client.attach_pixels_to(surface, 1, 1, &[RED]);
                surface.commit();
            },
            Error::PixelFormat,
        ),
        (
            |_, surface, said| {
                surface.destroy();
                said.set_chroma_location(ChromaLocation::Type0);
            },
            Error::Inert,
        ),
    ];
    let mut compositor = manual_compositor();
    let mut staying = Client::connect(&mut compositor);
    open_and_commit(&mut compositor, &mut staying, BLUE);
    for (at, (story, expected)) in stories.into_iter().enumerate() {
        let mut leaving = Client::connect(&mut compositor);
        let surface = leaving.bare_surface();
        let manager = leaving.bind_colour_representation();
        let said = leaving.colour_representation_of(&manager, &surface);
        story(&mut leaving, &surface, &said);
        let error = leaving.protocol_error(&mut compositor);
        let expected = ProtocolError {
            interface: SURFACE.to_owned(),
            code: expected.into(),
        };
        assert_eq!(error, expected, "story {at}");
        staying.roundtrip(&mut compositor);
    }

    let mut twice = Client::connect(&mut compositor);
    let surface = twice.bare_surface();
    let manager = twice.bind_colour_representation();
    twice.colour_representation_of(&manager, &surface);
    twice.colour_representation_of(&manager, &surface);
    let error = twice.protocol_error(&mut compositor);
    assert_eq!(error.code, 1, "{error:?}");
    staying.roundtrip(&mut compositor);
}

/// A video that its client says holds red, green and blue.
#[test]
fn a_video_said_to_hold_colours_ends_its_client() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    if !offers_linear_argb8888(&compositor, &client) {
        return;
    }
    let window = client.open_window(&mut compositor);
    client.ack(window);
    let surface = client.window(window).surface.clone();
    let manager = client.bind_colour_representation();
    let said = client.colour_representation_of(&manager, &surface);
    said.set_coefficients_and_range(Coefficients::Identity, Range::Full);
    let video = video_of(&mut client, GREEN_CHROMA);
    client.attach_buffer(window, &video, 256, 256);
    client.commit(window);
    let error = client.protocol_error(&mut compositor);
    assert_eq!(error.interface, SURFACE);
    assert_eq!(error.code, u32::from(Error::PixelFormat));
}

/// Yuna keeps a record of a surface that has had such an object until the surface goes, and of the objects
/// until they go, by their client's request or with it.
#[test]
fn colour_representations_are_forgotten_with_their_surface_and_their_client() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let windows = [RED, BLUE].map(|colour| open_and_commit(&mut compositor, &mut client, colour));
    assert_eq!(compositor.colour_representation_records(), (0, 0));
    let manager = client.bind_colour_representation();
    let [first, _second] = windows.map(|window| {
        let surface = client.window(window).surface.clone();
        client.colour_representation_of(&manager, &surface)
    });
    client.roundtrip(&mut compositor);
    assert_eq!(compositor.colour_representation_records(), (2, 2));
    first.destroy();
    client.roundtrip(&mut compositor);
    assert_eq!(compositor.colour_representation_records(), (2, 1));
    client.close(windows[0]);
    client.window(windows[0]).surface.destroy();
    client.roundtrip(&mut compositor);
    assert_eq!(compositor.colour_representation_records(), (1, 1));
    drop(client);
    let mut other = Client::connect(&mut compositor);
    other.roundtrip(&mut compositor);
    assert_eq!(compositor.colour_representation_records(), (0, 0));
}
