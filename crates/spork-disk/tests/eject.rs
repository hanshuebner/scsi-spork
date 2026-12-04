//! Eject buttons: debouncing, short and long presses, and the buttons of
//! each ID (DSK-84, DSK-85, PLT-091, PLT-092).

use spork_config::DeviceType;
use spork_disk::eject::{Button, LONG_MS, Press, assign, ejectable};

/// Feeds `(down, ms)` samples and collects the presses with their times.
fn run(samples: &[(bool, u32)]) -> Vec<(Press, u32)> {
    let mut b = Button::new();
    samples
        .iter()
        .filter_map(|&(down, t)| b.sample(down, t).map(|p| (p, t)))
        .collect()
}

/// Samples every 10 ms from `from` to `to`, the button `down`.
fn hold(down: bool, from: u32, to: u32) -> Vec<(bool, u32)> {
    (from..to).step_by(10).map(|t| (down, t)).collect()
}

#[test]
fn plt_091_dsk_84_short_press_acts_on_release() {
    let mut s = hold(false, 0, 100);
    s.extend(hold(true, 100, 400));
    s.extend(hold(false, 400, 600));
    assert_eq!(run(&s), [(Press::Short, 450)]);
}

#[test]
fn plt_091_bounces_shorter_than_50_ms_are_ignored() {
    let mut s = hold(false, 0, 100);
    // Contact bounce: 20 ms closed, 10 ms open, 20 ms closed.
    s.extend([
        (true, 100),
        (true, 110),
        (false, 120),
        (true, 130),
        (true, 140),
    ]);
    s.extend(hold(false, 150, 400));
    assert_eq!(run(&s), []);
    // A release bounce does not end the press early.
    let mut s = hold(true, 0, 300);
    s.extend([(false, 300), (true, 310)]);
    s.extend(hold(true, 320, 500));
    s.extend(hold(false, 500, 600));
    assert_eq!(run(&s), [(Press::Short, 550)]);
}

#[test]
fn plt_091_dsk_84_long_press_acts_after_two_seconds_once() {
    let mut s = hold(false, 0, 100);
    s.extend(hold(true, 100, 3000));
    s.extend(hold(false, 3000, 3200));
    let presses = run(&s);
    assert_eq!(presses, [(Press::Long, 100 + LONG_MS)]);
}

#[test]
fn plt_091_sparse_samples_and_a_wrapping_clock() {
    // Samples while the bus is busy can be far apart.
    let start = u32::MAX - 30;
    let s = [
        (false, start),
        (true, start + 10),
        (true, start.wrapping_add(200)),
        (false, start.wrapping_add(900)),
        (false, start.wrapping_add(1000)),
    ];
    assert_eq!(run(&s), [(Press::Short, start.wrapping_add(1000))]);
}

#[test]
fn plt_091_tap_9_ejectable_types() {
    for t in [
        DeviceType::Optical,
        DeviceType::Removable,
        DeviceType::MagnetoOptical,
        DeviceType::Floppy,
        DeviceType::Zip100,
        DeviceType::Tape,
    ] {
        assert!(ejectable(t), "{t:?}");
    }
    assert!(!ejectable(DeviceType::Fixed));
}

#[test]
fn dsk_85_plt_092_automatic_assignment_to_the_first_two() {
    // IDs 1, 3 and 5 are ejectable.
    let (masks, auto) = assign([0; 16], 0b10_1010);
    assert!(auto);
    assert_eq!(masks[..6], [0, 1, 0, 2, 0, 0]);
}

#[test]
fn dsk_84_configured_buttons_and_fixed_disks() {
    let mut set = [0u8; 16];
    set[0] = 3; // a fixed disk: ignored
    set[4] = 2;
    set[5] = 3;
    let (masks, auto) = assign(set, 0b11_0010);
    assert!(!auto);
    assert_eq!(masks[..6], [0, 0, 0, 0, 2, 3]);
}
