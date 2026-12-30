use super::*;

fn room(backwards: bool) -> Room {
    Room {
        x: 1_003,
        width: 100,
        backwards,
    }
}

#[test]
fn patterns_fill_the_leader_from_its_start() {
    // 4 * 25 fit exactly.
    assert_eq!(room(false).patterns(25, 25, None), (4, 1_003));
    assert_eq!(room(true).patterns(25, 25, None), (4, 1_003));
    // 30, 60 and 90 with one of 10 at the end
    assert_eq!(room(false).patterns(30, 10, None), (4, 1_003));
    assert_eq!(room(true).patterns(30, 11, None), (3, 1_103 - 60 - 11));
}

/// Multiples of the width from the anchor
#[test]
fn patterns_are_in_step() {
    // 1020, 1040, 1060, 1080 of 1003 to 1103
    assert_eq!(room(false).patterns(20, 20, Some(0)), (4, 1_020));
    // From 2000 to the left: they begin at 1100, 1080, 1060, 1040, 1020.
    assert_eq!(room(true).patterns(20, 17, Some(2_000)), (5, 1_020 - 17));
}

#[test]
fn nothing_fits_into_too_little_room() {
    for (pitch, last) in [(101, 101), (0, 0), (-5, 3)] {
        assert_eq!(room(false).patterns(pitch, last, None).0, 0);
    }
    // It would fit, but not in step.
    assert_eq!(room(false).patterns(90, 90, Some(0)).0, 0);
    let wide = Room {
        width: Mpt::from(i32::MAX),
        ..room(false)
    };
    assert_eq!(wide.patterns(1, 1, None).0, MOST);
}
