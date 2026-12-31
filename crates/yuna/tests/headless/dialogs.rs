//! Dialogs. `xdg-dialog-v1`: a toplevel's modal hint is recorded and taken back; its dialog object or
//! its toplevel may go first. `xdg-foreign-unstable-v2`: a window whose parent is another program's.

use yuna_core::Compositor;
use yuna_ipc::Command;
use yuna_types::WindowId;

use crate::client::Client;
use crate::{
    BLUE, OUTPUT, RED, advance_to, assert_rests, boundary, manual_compositor, open_and_commit,
    owner,
};

/// Story 8: a modal dialog is recorded, then unset. Its dialog object destroyed first takes the
/// hint back; its toplevel destroyed first, then the dialog object, is survived, and the other
/// window keeps drawing.
#[test]
fn a_modal_hint_is_recorded_and_either_object_may_go_first() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let start = compositor.now();
    let parent = open_and_commit(&mut compositor, &mut client, RED);
    let child = open_and_commit(&mut compositor, &mut client, BLUE);
    client.set_parent(child, parent);
    let dialog = client.get_dialog(child);
    client.roundtrip(&mut compositor);
    advance_to(&mut compositor, &mut client, boundary(start, 1));
    assert!(!compositor.is_modal(WindowId(2)));

    client.set_modal(dialog, true);
    client.roundtrip(&mut compositor);
    assert!(compositor.is_modal(WindowId(2)));
    assert!(!compositor.is_modal(WindowId(1)));
    client.set_modal(dialog, false);
    client.roundtrip(&mut compositor);
    assert!(!compositor.is_modal(WindowId(2)));

    // The dialog object goes first: the hint goes with it.
    client.set_modal(dialog, true);
    client.destroy_dialog(dialog);
    client.roundtrip(&mut compositor);
    assert!(!compositor.is_modal(WindowId(2)));

    // The toplevel goes first, then its dialog object.
    let dialog = client.get_dialog(child);
    client.set_modal(dialog, true);
    client.roundtrip(&mut compositor);
    assert!(compositor.is_modal(WindowId(2)));
    client.close(child);
    client.roundtrip(&mut compositor);
    assert!(!compositor.is_modal(WindowId(2)));
    client.destroy_dialog(dialog);
    client.roundtrip(&mut compositor);

    client.request_frame(parent);
    client.commit(parent);
    client.roundtrip(&mut compositor);
    advance_to(&mut compositor, &mut client, boundary(start, 2));
    assert_eq!(client.window(parent).frames.len(), 2);
    assert_rests(&mut compositor);
}

/// The windows shown, the lowest first.
fn shown(compositor: &Compositor) -> Vec<u64> {
    let placed = compositor.layout().arrange(OUTPUT).expect("the output");
    placed.iter().map(|placed| placed.window.0).collect()
}

fn focus(compositor: &mut Compositor, window: u64) {
    compositor
        .command(owner(), Command::FocusWindow(WindowId(window)))
        .expect("the window takes the focus");
}

/// A program shows a dialog over its window; another, given the handle of that dialog, opens a file
/// chooser over it: it floats there, and stays above it whichever has the focus. Once the program takes
/// the dialog's handle back, the chooser is told, and is above it no more.
#[test]
fn a_file_chooser_of_another_program_stays_above_the_window_that_asked_for_it() {
    let mut compositor = manual_compositor();
    let mut program = Client::connect(&mut compositor);
    let mut chooser = Client::connect(&mut compositor);
    let start = compositor.now();
    let main = open_and_commit(&mut compositor, &mut program, RED);
    let asks = program.create_window();
    program.set_parent(asks, main);
    map(&mut compositor, &mut program, asks);
    let (export, handle) = program.export(&mut compositor, asks);

    let file = chooser.create_window();
    let import = chooser.import(&handle);
    chooser.set_foreign_parent(import, file);
    map(&mut compositor, &mut chooser, file);
    assert_eq!(shown(&compositor), [1, 2, 3]);
    assert!(
        compositor
            .layout()
            .window(WindowId(3))
            .expect("open")
            .floating
    );
    focus(&mut compositor, 2);
    assert_eq!(shown(&compositor), [1, 2, 3]);

    program.unexport(export);
    program.roundtrip(&mut compositor);
    chooser.roundtrip(&mut compositor);
    assert!(chooser.import_ended(import));
    focus(&mut compositor, 2);
    assert_eq!(shown(&compositor), [1, 3, 2]);

    // One named once the window is open.
    let (_, handle) = program.export(&mut compositor, asks);
    let import = chooser.import(&handle);
    chooser.set_foreign_parent(import, file);
    chooser.roundtrip(&mut compositor);
    assert_eq!(shown(&compositor), [1, 2, 3]);
    // The program goes: its windows close, and the chooser stays, told so.
    drop(program);
    chooser.roundtrip(&mut compositor);
    chooser.roundtrip(&mut compositor);
    assert!(chooser.import_ended(import));
    assert_eq!(shown(&compositor), [3]);
    for k in 1..=2 {
        advance_to(&mut compositor, &mut chooser, boundary(start, k));
    }
    assert_rests(&mut compositor);
}

/// A parent that opens after the window that names it is its parent from then on; a tiled window that
/// names one stays tiled.
#[test]
fn a_parent_counts_whenever_it_is_named_and_whenever_it_opens() {
    let mut compositor = manual_compositor();
    let mut client = Client::connect(&mut compositor);
    let parent = client.create_window();
    let early = client.create_window();
    client.set_parent(early, parent);
    map(&mut compositor, &mut client, early);
    let late = open_and_commit(&mut compositor, &mut client, RED);
    map(&mut compositor, &mut client, parent);
    client.set_parent(late, parent);
    client.roundtrip(&mut compositor);

    let layout = compositor.layout();
    let parent = Some(WindowId(3));
    assert_eq!(layout.parent(WindowId(1)), parent);
    assert_eq!(layout.parent(WindowId(2)), parent);
    let late = layout.window(WindowId(2)).expect("open");
    assert!(!late.floating);
}

/// Shows `window`, created and not committed yet, at a dialog's size.
fn map(compositor: &mut Compositor, client: &mut Client, window: usize) {
    client.commit(window);
    client.roundtrip(compositor);
    client.ack(window);
    client.attach(window, 300, 200, BLUE);
    client.commit(window);
    client.roundtrip(compositor);
}
