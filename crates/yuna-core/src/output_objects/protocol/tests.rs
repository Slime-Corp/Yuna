use super::*;

const ONE: OutputId = OutputId(1);
/// The client of every object but another's.
const CLIENT: u64 = 1;

fn object(id: u32, version: u32) -> ObjectHandle {
    ObjectHandle::synthetic(CLIENT, id, version)
}

fn surface(client: u64) -> ObjectId {
    ObjectId::synthetic(client, 50)
}

/// An output of 3840 × 2160 at 60 Hz and scale 1.5, its corner at (100, 0).
fn place() -> OutputPlace {
    OutputPlace {
        position: (100, 0),
        size: (3840, 2160),
        refresh: 60_000,
        scale: 1.5,
    }
}

fn one_output() -> OutputObjects {
    let mut module = OutputObjects::default();
    let name = OutputName {
        name: "A-1".to_owned(),
        make: "Maker".to_owned(),
        model: "Model".to_owned(),
    };
    module.output_added(ONE, name, place());
    module
}

/// What was told to `wl_output` objects.
fn to_outputs(told: Vec<Told>) -> Vec<OutputEvent> {
    let told = told.into_iter();
    told.map(|told| match told {
        Told::Output(_, event) => event,
        other => panic!("{other:?}"),
    })
    .collect()
}

fn to_xdg_outputs(told: Vec<Told>) -> Vec<XdgOutputEvent> {
    let told = told.into_iter();
    told.filter_map(|told| match told {
        Told::XdgOutput(_, event) => Some(event),
        _ => None,
    })
    .collect()
}

fn geometry(position: (i32, i32)) -> OutputEvent {
    OutputEvent::Geometry {
        position,
        make: "Maker".to_owned(),
        model: "Model".to_owned(),
    }
}

const MODE: OutputEvent = OutputEvent::Mode {
    size: (3840, 2160),
    refresh: 60_000,
};

#[test]
fn an_output_bound_tells_what_its_version_has() {
    let mut module = one_output();
    let first = module.bound(ONE, &object(3, 1), 1.0);
    assert_eq!(to_outputs(first), [geometry((100, 0)), MODE]);
    let second = module.bound(ONE, &object(4, 2), 1.0);
    let scale_and_done = [OutputEvent::Scale(2), OutputEvent::Done];
    assert_eq!(to_outputs(second)[2..], scale_and_done);
    let in_x11_pixels = module.bound(ONE, &object(6, 2), 2.0);
    assert_eq!(to_outputs(in_x11_pixels)[2], OutputEvent::Scale(1));
    let fourth = module.bound(ONE, &object(5, 4), 1.0);
    let named = [
        OutputEvent::Name("A-1".to_owned()),
        OutputEvent::Description("Maker - Model - A-1".to_owned()),
    ];
    assert_eq!(to_outputs(fourth)[2..4], named);
}

#[test]
fn an_xdg_output_tells_logical_units_or_its_clients() {
    let mut module = one_output();
    module.bound(ONE, &object(3, 4), 1.0);
    let told = module.xdg_output_asked(&object(6, 3), object(3, 4).id(), 1.0);
    let done = Told::Output(object(3, 4).id().clone(), OutputEvent::Done);
    assert_eq!(told.last(), Some(&done));
    let events = to_xdg_outputs(told);
    let logical = [
        XdgOutputEvent::LogicalPosition(100, 0),
        XdgOutputEvent::LogicalSize(2560, 1440),
    ];
    assert_eq!(events[..2], logical);
    assert_eq!(events.len(), 4, "named, and ended by `wl_output`");

    // Xwayland's units are the output's pixels.
    let told = module.xdg_output_asked(&object(7, 1), object(3, 4).id(), 1.5);
    let pixels = [
        XdgOutputEvent::LogicalPosition(150, 0),
        XdgOutputEvent::LogicalSize(3840, 2160),
        XdgOutputEvent::Done,
    ];
    assert_eq!(to_xdg_outputs(told), pixels);
}

#[test]
fn a_change_tells_what_changed_and_that_it_is_all() {
    let mut module = one_output();
    module.bound(ONE, &object(3, 4), 1.0);
    let done = [OutputEvent::Done];
    assert_eq!(to_outputs(module.changed(ONE, place())), done);
    let moved = OutputPlace {
        position: (0, 0),
        ..place()
    };
    let told = to_outputs(module.changed(ONE, moved));
    assert_eq!(told, [geometry((0, 0)), OutputEvent::Done]);
    let rescaled = OutputPlace {
        scale: 3.0,
        ..moved
    };
    module.xdg_output_asked(&object(6, 3), object(3, 4).id(), 1.0);
    let mut told = module.changed(ONE, rescaled);
    let xdg = told.remove(0);
    let smaller = XdgOutputEvent::LogicalSize(1280, 720);
    assert_eq!(xdg, Told::XdgOutput(object(6, 3).id().clone(), smaller));
    let scale = [OutputEvent::Scale(3), OutputEvent::Done];
    assert_eq!(to_outputs(told), scale);
}

#[test]
fn a_surface_enters_once_its_own_clients_objects_alone() {
    let mut module = one_output();
    module.bound(ONE, &object(3, 4), 1.0);
    module.bound(ONE, &ObjectHandle::synthetic(2, 3, 4), 1.0);
    let enter = |output: u32| Told::Enter {
        surface: surface(CLIENT),
        output: object(output, 4).id().clone(),
    };
    assert_eq!(module.enter(ONE, &surface(CLIENT)), [enter(3)]);
    assert_eq!(module.enter(ONE, &surface(CLIENT)), []);
    // An object bound later is told the surfaces shown already.
    let told = module.bound(ONE, &object(8, 4), 1.0);
    assert_eq!(told.last(), Some(&enter(8)));

    let leave = |output: u32| Told::Leave {
        surface: surface(CLIENT),
        output: object(output, 4).id().clone(),
    };
    let left = module.leave(ONE, &surface(CLIENT));
    assert_eq!(left, [leave(3), leave(8)]);
    assert_eq!(module.leave(ONE, &surface(CLIENT)), []);
    module.enter(ONE, &surface(CLIENT));
    module.surface_destroyed(&surface(CLIENT));
    assert_eq!(module.records(), (1, 3, 0));
}

#[test]
fn an_output_gone_is_named_by_no_request_and_forgotten_with_its_global() {
    let mut module = one_output();
    let bound = object(3, 4);
    module.bound(ONE, &bound, 1.0);
    module.enter(ONE, &surface(CLIENT));
    assert_eq!(module.output_of(bound.id()), Some(ONE));

    module.output_removed(ONE);
    assert_eq!(module.output_of(bound.id()), None);
    assert_eq!(module.enter(ONE, &surface(CLIENT)), []);
    // Bound before its client reads that it went.
    assert!(!module.bound(ONE, &object(4, 4), 1.0).is_empty());

    module.global_destroyed(ONE);
    assert_eq!(module.bound(ONE, &object(5, 4), 1.0), []);
    assert_eq!(module.xdg_output_asked(&object(6, 3), bound.id(), 1.0), []);
    module.object_destroyed(bound.id());
    module.object_destroyed(object(4, 4).id());
    assert_eq!(module.records(), (0, 0, 0));
}
