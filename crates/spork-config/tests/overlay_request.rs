use spork_config::overlay_request::{Action, REQUEST_BYTES, Request};

fn round_trip(r: Request<'_>) {
    let mut buf = [0u8; REQUEST_BYTES];
    let n = r.write(&mut buf).expect("written");
    assert_eq!(Request::parse(&buf[..n]), Some(r));
}

#[test]
fn dsk_110_dsk_107_dsk_109_requests_survive_the_card() {
    round_trip(Request {
        action: Action::Discard,
        image: b"/HD4.hda",
        to: None,
    });
    round_trip(Request {
        action: Action::Consolidate,
        image: b"/disks/Mac OS 7.hda",
        to: None,
    });
    round_trip(Request {
        action: Action::Copy,
        image: b"/HD4.vhd",
        to: Some(b"/HD4-merged.vhd"),
    });
}

#[test]
fn dsk_109_a_copy_needs_its_new_file_and_others_take_none() {
    let mut buf = [0u8; REQUEST_BYTES];
    assert_eq!(
        Request {
            action: Action::Copy,
            image: b"/a",
            to: None
        }
        .write(&mut buf),
        None
    );
    assert_eq!(
        Request {
            action: Action::Discard,
            image: b"/a",
            to: Some(b"/b")
        }
        .write(&mut buf),
        None
    );
    assert_eq!(Request::parse(b"copy /a\n"), None);
}

#[test]
fn dsk_111_a_bad_request_is_not_carried_out() {
    let mut buf = [0u8; REQUEST_BYTES];
    assert_eq!(
        Request {
            action: Action::Discard,
            image: b"/a\nb",
            to: None
        }
        .write(&mut buf),
        None
    );
    assert_eq!(
        Request {
            action: Action::Discard,
            image: b"",
            to: None
        }
        .write(&mut buf),
        None
    );
    assert_eq!(Request::parse(b"erase /a\n"), None);
    assert_eq!(Request::parse(b"discard\n"), None);
    assert_eq!(Request::parse(b""), None);
    assert_eq!(
        Request::parse(b"discard /HD4.hda\r\n"),
        Some(Request {
            action: Action::Discard,
            image: b"/HD4.hda",
            to: None
        })
    );
}
