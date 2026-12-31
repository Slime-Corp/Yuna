use std::os::unix::fs::FileExt;

use super::*;

const ARGB: u32 = u32::from_le_bytes(*b"AR24");
const XRGB: u32 = u32::from_le_bytes(*b"XR24");
const TILED: u64 = 0x0200_0000_0000_0001;
const DEVICE: u64 = 0xE280;

fn protocol() -> LinuxDmabuf {
    let formats = vec![(ARGB, LINEAR), (ARGB, TILED), (XRGB, TILED)];
    LinuxDmabuf::new(formats, DEVICE).expect("the table is written")
}

fn object(version: u32) -> ObjectHandle {
    ObjectHandle::synthetic(1, 10, version)
}

/// A file of `size` bytes.
fn file(size: u64) -> OwnedFd {
    let file = File::from(memfd_create("yuna-test", MemfdFlags::CLOEXEC).expect("a memfd"));
    file.set_len(size).expect("it takes its size");
    file.into()
}

/// A plane of 4 rows of 40 bytes at `offset`, in a file of 160.
fn plane(index: u32, offset: u32, modifier: u64) -> ParamsRequest {
    ParamsRequest::Add {
        file: file(160),
        index,
        offset,
        stride: 40,
        modifier,
    }
}

fn image(width: i32, height: i32, format: u32) -> Image {
    Image {
        width,
        height,
        format,
        flags: 0,
    }
}

const FITS: Image = Image {
    width: 10,
    height: 4,
    format: ARGB,
    flags: 0,
};

/// What an object of `version` comes to that is asked `requests`: the last one's answer.
fn asked(version: u32, requests: Vec<ParamsRequest>) -> Result<Option<Described>, u32> {
    let mut protocol = protocol();
    let object = object(version);
    protocol.params_created(&object);
    let mut last = Ok(None);
    for request in requests {
        assert!(last.is_ok(), "an error before the last request: {last:?}");
        last = protocol
            .handle_params_request(&object, request)
            .map_err(|error| {
                assert_eq!(error.object, *object.id());
                error.code
            });
    }
    last
}

#[test]
fn a_client_is_told_formats_as_its_version_knows_them() {
    let protocol = protocol();
    // One before modifiers is told those whose layout every driver knows.
    assert_eq!(protocol.told_at_bind(1), [FormatEvent::Format(ARGB)]);
    let all = [
        FormatEvent::Modifier(ARGB, LINEAR),
        FormatEvent::Modifier(ARGB, TILED),
        FormatEvent::Modifier(XRGB, TILED),
    ];
    assert_eq!(protocol.told_at_bind(3), all);
    assert_eq!(protocol.told_at_bind(4), []);

    let feedback = protocol.feedback(5);
    assert_eq!((feedback.names_main_device, feedback.flags), (true, 0));
    let feedback = protocol.feedback(6);
    assert_eq!(
        (feedback.names_main_device, feedback.flags),
        (false, SAMPLING)
    );
    assert_eq!((feedback.device, feedback.formats), (DEVICE, 3));
}

/// Every client maps the table of the formats: none can change it under the others.
#[test]
fn the_table_lists_the_formats_and_never_changes() {
    let protocol = protocol();
    let mut entries = [0; 48];
    protocol
        .table
        .read_exact_at(&mut entries, 0)
        .expect("three entries");
    let mut last = [0; 16];
    last[..4].copy_from_slice(&XRGB.to_ne_bytes());
    last[8..].copy_from_slice(&TILED.to_ne_bytes());
    assert_eq!(entries[32..], last);
    assert_eq!(file_size(protocol.table.as_fd()), Some(48));
    assert!(protocol.table.write_at(&[1], 0).is_err());
    assert!(protocol.table.set_len(16).is_err());
}

#[test]
fn a_buffer_is_described_as_its_client_says() {
    let device = 7u64.to_ne_bytes().to_vec();
    let described = asked(
        6,
        vec![
            // In any order.
            plane(1, 0, TILED),
            plane(0, 0, TILED),
            ParamsRequest::SetSamplingDevice(device),
            ParamsRequest::Create(Image { flags: 5, ..FITS }),
        ],
    );
    let described = described.expect("no error").expect("a buffer");
    assert_eq!(described.size, (10, 4));
    assert_eq!((described.format, described.modifier), (ARGB, TILED));
    assert_eq!((described.flags, described.device), (5, Some(7)));
    assert_eq!(described.planes.len(), 2);
}

#[test]
fn what_breaks_the_protocol_is_the_error_it_names() {
    let create = ParamsRequest::Create;
    let device = |size| ParamsRequest::SetSamplingDevice(vec![0; size]);
    let whole = || plane(0, 0, LINEAR);
    let cases = [
        ("made twice", 0, vec![whole(), create(FITS), create(FITS)]),
        (
            "a plane once made",
            0,
            vec![whole(), create(FITS), plane(1, 0, LINEAR)],
        ),
        (
            "a device once made",
            0,
            vec![whole(), create(FITS), device(8)],
        ),
        ("a fifth plane", 1, vec![plane(4, 0, LINEAR)]),
        ("a plane twice", 2, vec![whole(), whole()]),
        ("no plane", 3, vec![create(FITS)]),
        ("no first plane", 3, vec![plane(1, 0, LINEAR), create(FITS)]),
        (
            "a plane left out",
            3,
            vec![whole(), plane(2, 0, LINEAR), create(FITS)],
        ),
        ("two modifiers", 4, vec![whole(), plane(1, 0, TILED)]),
        (
            "a format not offered",
            4,
            vec![whole(), create(image(10, 4, 1))],
        ),
        ("no width", 5, vec![whole(), create(image(0, 4, ARGB))]),
        ("no height", 5, vec![whole(), create(image(10, 0, ARGB))]),
        (
            "a height below 0",
            5,
            vec![whole(), create(image(10, -1, ARGB))],
        ),
        (
            "a row too many",
            6,
            vec![whole(), create(image(10, 5, ARGB))],
        ),
        (
            "a plane too far",
            6,
            vec![plane(0, 1, LINEAR), create(FITS)],
        ),
        (
            "a second plane without a row",
            6,
            vec![whole(), plane(1, 121, LINEAR), create(FITS)],
        ),
        (
            "a plane past any file",
            6,
            vec![
                plane(0, u32::MAX, LINEAR),
                create(image(10, i32::MAX, ARGB)),
            ],
        ),
        ("a device too short", 8, vec![device(4)]),
        ("a device too long", 8, vec![device(16)]),
    ];
    for (what, code, requests) in cases {
        let answer = asked(6, requests);
        assert_eq!(answer.map(|_| ()), Err(code), "{what}");
    }
    // A second plane may have fewer rows than the image: one is all that is known.
    let subsampled = vec![whole(), plane(1, 120, LINEAR), create(FITS)];
    assert!(asked(6, subsampled).is_ok_and(|made| made.is_some()));
    // Its format is offered, not with this modifier: the renderer refuses it, and its client lives.
    let not_together = vec![whole(), create(image(10, 4, XRGB))];
    assert!(asked(6, not_together).is_ok_and(|made| made.is_some()));
    // The first modifier counts, for a client of before the rule.
    let two = vec![whole(), plane(1, 0, TILED), create(FITS)];
    let made = asked(4, two).expect("no error").expect("a buffer");
    assert_eq!(made.modifier, LINEAR);
}

#[test]
fn an_object_is_kept_until_it_goes() {
    let mut protocol = protocol();
    let object = object(6);
    protocol.params_created(&object);
    let made = protocol.described(&object, FITS);
    assert!(made.is_err_and(|error| error.code == 3));
    assert_eq!(protocol.records(), 1);
    protocol.params_destroyed(object.id());
    assert_eq!(protocol.records(), 0);
}

/// A client that describes buffers without making them holds so many of Yuna's descriptors and no
/// more: one past them fails, whatever is said of it, and the other clients are not refused.
#[test]
fn a_client_describes_so_many_planes_at_once_and_no_more() {
    let mut protocol = protocol();
    let params = |client, id| ObjectHandle::synthetic(client, id, 6);
    let add = |protocol: &mut LinuxDmabuf, object: &ObjectHandle, index| {
        let added = protocol.handle_params_request(object, plane(index, 0, LINEAR));
        assert!(added.is_ok_and(|made| made.is_none()));
    };
    let bound = u32::try_from(MAX_PLANES_DESCRIBED_PER_CLIENT).expect("a small bound");
    // One of two planes, the second past the bound: the first is let go.
    let past = params(1, bound);
    protocol.params_created(&past);
    add(&mut protocol, &past, 0);
    for id in 1..bound {
        protocol.params_created(&params(1, id));
        add(&mut protocol, &params(1, id), 0);
    }
    add(&mut protocol, &past, 1);
    add(&mut protocol, &past, 2);
    let held = |protocol: &LinuxDmabuf, client| {
        let held = protocol.planes.get(&ClientId::synthetic(client));
        held.copied().unwrap_or(0)
    };
    assert_eq!(held(&protocol, 1), MAX_PLANES_DESCRIBED_PER_CLIENT - 1);
    let refused = protocol.described(&past, FITS).expect("no error");
    assert_eq!((refused.size, refused.planes.len()), ((10, 4), 0));

    let other = params(2, 1);
    protocol.params_created(&other);
    add(&mut protocol, &other, 0);
    let made = protocol.described(&other, FITS).expect("no error");
    assert_eq!(made.planes.len(), 1);

    // One made or destroyed gives its place back.
    assert!(protocol.described(&params(1, 1), FITS).is_ok());
    protocol.params_destroyed(params(1, 2).id());
    assert_eq!(held(&protocol, 1), MAX_PLANES_DESCRIBED_PER_CLIENT - 3);
    for id in 1..=bound {
        protocol.params_destroyed(params(1, id).id());
    }
    protocol.params_destroyed(other.id());
    assert_eq!(protocol.records(), 0);
}
