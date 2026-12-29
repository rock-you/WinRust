//! Win+arrow keys without Explorer: where the window in front goes (snapping by keyboard, Windows 11 style). Explorer
//! does this itself when it is the shell; without it nothing did. Pure geometry and the state table, so it also compiles
//! and tests on the host (`rustc --test plugins/topbar/src/winkeys.rs`). Rectangles are [left, top, right, bottom].

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Arrow {
    Left,
    Right,
    Up,
    Down,
}

/// The places a window snaps to: halves and quarters of its monitor's work area.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Slot {
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

pub(crate) fn is_portrait(work: [i32; 4]) -> bool {
    (work[3] - work[1]) > (work[2] - work[0])
}

pub(crate) fn slot_for_monitor(slot: Slot, portrait: bool) -> Slot {
    match (slot, portrait) {
        (Slot::Left, true) => Slot::Top,
        (Slot::Right, true) => Slot::Bottom,
        (Slot::Top, false) => Slot::Left,
        (Slot::Bottom, false) => Slot::Right,
        (s, _) => s,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum State {
    Normal,
    Maximized,
    Snapped(Slot),
}

/// What one Win+arrow press does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Step {
    /// snap on the window's own monitor
    Snap(Slot),
    /// snap on the next monitor in the arrow's direction (wrapping around across monitors; with only one, nothing happens)
    SnapNext(Slot),
    Maximize,
    /// back to the size and place it had before it was snapped or maximized
    Restore,
    Minimize,
    Nothing,
}

/// One press of Win+`key` on a window in `state` on a landscape monitor.
#[cfg(test)]
pub(crate) fn step(state: State, key: Arrow) -> Step {
    step_for(state, key, false)
}

/// One press of Win+`key` on a window in `state`, using top/bottom halves on portrait monitors.
pub(crate) fn step_for(state: State, key: Arrow, portrait: bool) -> Step {
    use {Arrow as A, Slot as S, Step::*};
    match (state, key) {
        (State::Normal | State::Maximized, A::Left) => Snap(if portrait { S::Top } else { S::Left }),
        (State::Normal | State::Maximized, A::Right) => Snap(if portrait { S::Bottom } else { S::Right }),
        (State::Normal, A::Up) => Maximize,
        (State::Normal, A::Down) => Minimize,
        (State::Maximized, A::Up) => Nothing,
        (State::Maximized, A::Down) => Restore,
        (State::Snapped(s), k) => match (s, k) {
            (S::Top, A::Up) => Maximize,
            (S::Top, A::Down) | (S::Bottom, A::Up) => Restore,
            (S::Top, A::Left) => Snap(S::TopLeft),
            (S::Top, A::Right) => Snap(S::TopRight),
            (S::Bottom, A::Down) => Minimize,
            (S::Bottom, A::Left) => Snap(S::BottomLeft),
            (S::Bottom, A::Right) => Snap(S::BottomRight),
            (S::Left, A::Left) => SnapNext(S::Right),
            (S::Left, A::Right) | (S::Right, A::Left) => Restore,
            (S::Left, A::Up) => Snap(S::TopLeft),
            (S::Left, A::Down) => Snap(S::BottomLeft),
            (S::Right, A::Right) => SnapNext(S::Left),
            (S::Right, A::Up) => Snap(S::TopRight),
            (S::Right, A::Down) => Snap(S::BottomRight),
            (S::TopLeft | S::TopRight, A::Up) if portrait => Snap(S::Top),
            (S::TopLeft | S::TopRight, A::Up) => Maximize,
            (S::TopLeft, A::Down) if portrait => Snap(S::BottomLeft),
            (S::BottomLeft, A::Up) if portrait => Snap(S::TopLeft),
            (S::TopLeft, A::Down) | (S::BottomLeft, A::Up) => Snap(S::Left),
            (S::TopRight, A::Down) if portrait => Snap(S::BottomRight),
            (S::BottomRight, A::Up) if portrait => Snap(S::TopRight),
            (S::TopRight, A::Down) | (S::BottomRight, A::Up) => Snap(S::Right),
            (S::BottomLeft | S::BottomRight, A::Down) if portrait => Snap(S::Bottom),
            (S::BottomLeft | S::BottomRight, A::Down) => Minimize,
            (S::TopLeft, A::Right) => Snap(S::TopRight),
            (S::TopRight, A::Left) => Snap(S::TopLeft),
            (S::BottomLeft, A::Right) => Snap(S::BottomRight),
            (S::BottomRight, A::Left) => Snap(S::BottomLeft),
            (S::TopLeft, A::Left) => SnapNext(S::TopRight),
            (S::TopRight, A::Right) => SnapNext(S::TopLeft),
            (S::BottomLeft, A::Left) => SnapNext(S::BottomRight),
            (S::BottomRight, A::Right) => SnapNext(S::BottomLeft),
        },
    }
}

/// The visible frame a window in `slot` gets on a monitor with work area `work`.
pub(crate) fn slot_rect(slot: Slot, [l, t, r, b]: [i32; 4]) -> [i32; 4] {
    let (mx, my) = (l + (r - l) / 2, t + (b - t) / 2);
    match slot {
        Slot::Left => [l, t, mx, b],
        Slot::Right => [mx, t, r, b],
        Slot::Top => [l, t, r, my],
        Slot::Bottom => [l, my, r, b],
        Slot::TopLeft => [l, t, mx, my],
        Slot::TopRight => [mx, t, r, my],
        Slot::BottomLeft => [l, my, mx, b],
        Slot::BottomRight => [mx, my, r, b],
    }
}

/// The slot a window's visible `frame` fills, each edge within `tol` px (a window snapped by mouse or by another tool counts).
pub(crate) fn slot_of(frame: [i32; 4], work: [i32; 4], tol: i32) -> Option<Slot> {
    use Slot::*;
    [Left, Right, Top, Bottom, TopLeft, TopRight, BottomLeft, BottomRight]
        .into_iter()
        .find(|&s| slot_rect(s, work).iter().zip(frame).all(|(a, b)| (a - b).abs() <= tol))
}

/// The window's state for `step`.
pub(crate) fn state_of(maximized: bool, frame: [i32; 4], work: [i32; 4], tol: i32) -> State {
    if maximized {
        return State::Maximized;
    }
    slot_of(frame, work, tol).map_or(State::Normal, State::Snapped)
}

/// Does `r` cover the whole work area, as a maximized window does?
pub(crate) fn covers(r: [i32; 4], work: [i32; 4]) -> bool {
    r[0] <= work[0] && r[1] <= work[1] && r[2] >= work[2] && r[3] >= work[3]
}

/// The previous or next monitor, left to right then top to bottom, and round again as Windows does
/// (used by Win+Left/Right across monitors and Win+Shift+Left/Right).
pub(crate) fn cycle(cur: [i32; 4], all: &[[i32; 4]], key: Arrow) -> Option<usize> {
    let mut order: Vec<usize> = (0..all.len()).collect();
    order.sort_by_key(|&i| (all[i][0] + all[i][2], all[i][1] + all[i][3]));
    let at = order.iter().position(|&i| all[i] == cur)?;
    let n = order.len();
    let to = match key {
        Arrow::Left => (at + n - 1) % n,
        Arrow::Right => (at + 1) % n,
        Arrow::Up | Arrow::Down => return None,
    };
    (to != at).then(|| order[to])
}

/// The window rectangle that puts the visible frame at `target`: Windows 10/11 windows carry invisible resize borders
/// (`window` is GetWindowRect, `frame` the DWM extended frame bounds).
pub(crate) fn with_border(target: [i32; 4], window: [i32; 4], frame: [i32; 4]) -> [i32; 4] {
    [
        target[0] - (frame[0] - window[0]),
        target[1] - (frame[1] - window[1]),
        target[2] + (window[2] - frame[2]),
        target[3] + (window[3] - frame[3]),
    ]
}

/// Win+Shift+Left/Right: the same window on another monitor, at the same relative place, its size kept but never larger
/// than the target's work area.
pub(crate) fn move_to(r: [i32; 4], from: [i32; 4], to: [i32; 4]) -> [i32; 4] {
    let (fw, fh) = ((from[2] - from[0]).max(1), (from[3] - from[1]).max(1));
    let (tw, th) = (to[2] - to[0], to[3] - to[1]);
    let (w, h) = ((r[2] - r[0]).min(tw), (r[3] - r[1]).min(th));
    let left = to[0] + ((r[0] - from[0]) as i64 * tw as i64 / fw as i64) as i32;
    let top = to[1] + ((r[1] - from[1]) as i64 * th as i64 / fh as i64) as i32;
    let left = left.clamp(to[0], to[2] - w);
    let top = top.clamp(to[1], to[3] - h);
    [left, top, left + w, top + h]
}

/// The rectangle a snapped window restores to on `cur_work`: its saved place on the same monitor,
/// or mapped proportionally into `cur_work` (scaled for DPI) when snapped across to another monitor.
pub(crate) fn restore_rect(saved: [i32; 4], saved_work: [i32; 4], cur_work: [i32; 4], saved_dpi: i32, cur_dpi: i32) -> [i32; 4] {
    if saved_work == cur_work {
        return saved;
    }
    let (sw, sh) = ((saved[2] - saved[0]).max(1), (saved[3] - saved[1]).max(1));
    let (sd, cd) = (saved_dpi.max(96) as i64, cur_dpi.max(96) as i64);
    let (rw, rh) = ((sw as i64 * cd / sd).max(1) as i32, (sh as i64 * cd / sd).max(1) as i32);
    move_to([saved[0], saved[1], saved[0] + rw, saved[1] + rh], saved_work, cur_work)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Arrow::*;

    // the user's setup: a 2560x1080 monitor with the bar at the bottom, a 1080x2560 one to its right
    const MAIN: [i32; 4] = [0, 0, 2560, 1032];
    const SIDE: [i32; 4] = [2560, -820, 3640, 1656];

    #[test]
    fn a_normal_window_goes_to_a_half_maximizes_and_minimizes() {
        assert_eq!(step(State::Normal, Left), Step::Snap(Slot::Left));
        assert_eq!(step(State::Normal, Right), Step::Snap(Slot::Right));
        assert_eq!(step(State::Normal, Up), Step::Maximize);
        assert_eq!(step(State::Normal, Down), Step::Minimize);
    }

    #[test]
    fn a_maximized_window_snaps_or_comes_back_down() {
        assert_eq!(step(State::Maximized, Left), Step::Snap(Slot::Left));
        assert_eq!(step(State::Maximized, Right), Step::Snap(Slot::Right));
        assert_eq!(step(State::Maximized, Up), Step::Nothing);
        assert_eq!(step(State::Maximized, Down), Step::Restore);
    }

    #[test]
    fn a_half_goes_to_its_quarters_back_or_to_the_next_monitor() {
        let left = State::Snapped(Slot::Left);
        assert_eq!(step(left, Up), Step::Snap(Slot::TopLeft));
        assert_eq!(step(left, Down), Step::Snap(Slot::BottomLeft));
        assert_eq!(step(left, Right), Step::Restore);
        assert_eq!(step(left, Left), Step::SnapNext(Slot::Right));
        let right = State::Snapped(Slot::Right);
        assert_eq!(step(right, Left), Step::Restore);
        assert_eq!(step(right, Right), Step::SnapNext(Slot::Left));
    }

    #[test]
    fn quarters_move_within_the_monitor_and_up_or_down_from_there() {
        assert_eq!(step(State::Snapped(Slot::TopLeft), Up), Step::Maximize);
        assert_eq!(step(State::Snapped(Slot::TopLeft), Down), Step::Snap(Slot::Left));
        assert_eq!(step(State::Snapped(Slot::TopLeft), Right), Step::Snap(Slot::TopRight));
        assert_eq!(step(State::Snapped(Slot::BottomRight), Up), Step::Snap(Slot::Right));
        assert_eq!(step(State::Snapped(Slot::BottomRight), Down), Step::Minimize);
        assert_eq!(step(State::Snapped(Slot::BottomRight), Right), Step::SnapNext(Slot::BottomLeft));
    }

    #[test]
    fn every_state_and_key_has_an_answer_and_snapping_twice_the_same_way_moves_on() {
        let states = [State::Normal, State::Maximized].into_iter().chain(
            [Slot::Left, Slot::Right, Slot::Top, Slot::Bottom, Slot::TopLeft, Slot::TopRight, Slot::BottomLeft, Slot::BottomRight].map(State::Snapped),
        );
        for portrait in [false, true] {
            for s in states.clone() {
                for k in [Left, Right, Up, Down] {
                    if let Step::Snap(slot) = step_for(s, k, portrait) {
                        assert_ne!(State::Snapped(slot), s, "{s:?} + {k:?} (portrait={portrait}) must not stay where it is");
                    }
                }
            }
        }
    }

    #[test]
    fn portrait_orientation_maps_halves_and_transitions_vertically() {
        assert!(!is_portrait(MAIN));
        assert!(is_portrait(SIDE));
        assert_eq!(slot_for_monitor(Slot::Left, true), Slot::Top);
        assert_eq!(slot_for_monitor(Slot::Right, true), Slot::Bottom);
        assert_eq!(slot_for_monitor(Slot::Top, false), Slot::Left);
        assert_eq!(slot_for_monitor(Slot::Bottom, false), Slot::Right);
        assert_eq!(slot_for_monitor(Slot::TopLeft, true), Slot::TopLeft);
        assert_eq!(slot_rect(Slot::Top, SIDE), [2560, -820, 3640, 418]);
        assert_eq!(slot_rect(Slot::Bottom, SIDE), [2560, 418, 3640, 1656]);
        assert_eq!(slot_of([2560, -820, 3640, 418], SIDE, 16), Some(Slot::Top));
        assert_eq!(slot_of([2560, 418, 3640, 1656], SIDE, 16), Some(Slot::Bottom));
        assert_eq!(step_for(State::Normal, Left, true), Step::Snap(Slot::Top));
        assert_eq!(step_for(State::Normal, Right, true), Step::Snap(Slot::Bottom));
        assert_eq!(step_for(State::Snapped(Slot::Top), Up, true), Step::Maximize);
        assert_eq!(step_for(State::Snapped(Slot::Top), Down, true), Step::Restore);
        assert_eq!(step_for(State::Snapped(Slot::Bottom), Up, true), Step::Restore);
        assert_eq!(step_for(State::Snapped(Slot::Bottom), Down, true), Step::Minimize);
        assert_eq!(step_for(State::Snapped(Slot::TopLeft), Up, true), Step::Snap(Slot::Top));
        assert_eq!(step_for(State::Snapped(Slot::TopLeft), Down, true), Step::Snap(Slot::BottomLeft));
        assert_eq!(step_for(State::Snapped(Slot::BottomRight), Up, true), Step::Snap(Slot::TopRight));
        assert_eq!(step_for(State::Snapped(Slot::BottomRight), Down, true), Step::Snap(Slot::Bottom));
        // On portrait, Left/Right split a Top/Bottom half horizontally into quarters whilst Up/Down handle max/restore/min.
        assert_eq!(step_for(State::Snapped(Slot::Top), Left, true), Step::Snap(Slot::TopLeft));
        assert_eq!(step_for(State::Snapped(Slot::Top), Right, true), Step::Snap(Slot::TopRight));
        assert_eq!(step_for(State::Snapped(Slot::Bottom), Left, true), Step::Snap(Slot::BottomLeft));
        assert_eq!(step_for(State::Snapped(Slot::Bottom), Right, true), Step::Snap(Slot::BottomRight));
        assert_eq!(step_for(State::Snapped(Slot::TopLeft), Left, true), Step::SnapNext(Slot::TopRight));
    }

    #[test]
    fn slots_split_the_work_area_without_gaps() {
        assert_eq!(slot_rect(Slot::Left, MAIN), [0, 0, 1280, 1032]);
        assert_eq!(slot_rect(Slot::Right, MAIN), [1280, 0, 2560, 1032]);
        assert_eq!(slot_rect(Slot::TopRight, MAIN), [1280, 0, 2560, 516]);
        assert_eq!(slot_rect(Slot::BottomLeft, SIDE), [2560, 418, 3100, 1656]);
    }

    #[test]
    fn a_snapped_frame_is_recognized_within_the_tolerance_only() {
        assert_eq!(slot_of([0, 0, 1280, 1032], MAIN, 16), Some(Slot::Left));
        assert_eq!(slot_of([7, 0, 1273, 1025], MAIN, 16), Some(Slot::Left)); // snapped without counting the invisible border
        assert_eq!(slot_of([1280, 516, 2560, 1032], MAIN, 16), Some(Slot::BottomRight));
        assert_eq!(slot_of([100, 100, 900, 700], MAIN, 16), None);
        assert_eq!(slot_of([40, 0, 1280, 1032], MAIN, 16), None);
        assert_eq!(state_of(true, [0, 0, 1280, 1032], MAIN, 16), State::Maximized);
        assert_eq!(state_of(false, [100, 100, 900, 700], MAIN, 16), State::Normal);
    }

    #[test]
    fn cycle_wraps_across_monitors_and_handles_single_or_stacked() {
        let all = [MAIN, SIDE];
        assert_eq!(cycle(MAIN, &all, Right), Some(1));
        assert_eq!(cycle(SIDE, &all, Right), Some(0));
        assert_eq!(cycle(SIDE, &all, Left), Some(0));
        assert_eq!(cycle(MAIN, &all, Left), Some(1));
        assert_eq!(cycle(MAIN, &all, Up), None);
        assert_eq!(cycle(MAIN, &[MAIN], Right), None);
        let far = [3640, 0, 5560, 1080];
        assert_eq!(cycle(MAIN, &[far, SIDE, MAIN], Right), Some(1));
        assert_eq!(cycle(far, &[far, SIDE, MAIN], Right), Some(2));
        let top = [0, -1080, 1920, 0];
        let bot = [0, 0, 1920, 1040];
        assert_eq!(cycle(top, &[top, bot], Right), Some(1));
        assert_eq!(cycle(bot, &[top, bot], Right), Some(0));
    }

    #[test]
    fn restore_rect_keeps_same_monitor_and_projects_across_monitors() {
        let m1 = [0, 0, 1920, 1040];
        let m2 = [1920, 0, 3840, 1040];
        let saved = [100, 100, 900, 700];
        assert_eq!(restore_rect(saved, m1, m1, 96, 96), saved);
        assert_eq!(restore_rect(saved, m1, m2, 96, 96), [2020, 100, 2820, 700]);
        // DPI scaling and clamping when moving from a wider HiDPI monitor to a narrower 100% monitor
        let wide = [100, 100, 1500, 900];
        let projected = restore_rect(wide, MAIN, SIDE, 144, 96);
        assert_eq!(projected[2] - projected[0], 933);
        assert_eq!(projected[3] - projected[1], 533);
        assert!(projected[0] >= SIDE[0] && projected[2] <= SIDE[2] && projected[1] >= SIDE[1] && projected[3] <= SIDE[3]);
    }

    #[test]
    fn win_right_and_left_loop_through_all_halves_of_two_monitors() {
        let works = [[0, 0, 1920, 1040], [1920, 0, 3840, 1040]];
        let mut mon = 0usize;
        let mut rect = [100, 100, 900, 700];
        let mut saved = None;
        let mut visited = Vec::new();
        for _ in 0..7 {
            let st = state_of(false, rect, works[mon], 16);
            match step_for(st, Right, false) {
                Step::Snap(slot) => {
                    if st == State::Normal {
                        saved = Some((rect, works[mon]));
                    }
                    rect = slot_rect(slot, works[mon]);
                }
                Step::SnapNext(slot) => {
                    mon = cycle(works[mon], &works, Right).unwrap();
                    rect = slot_rect(slot, works[mon]);
                }
                Step::Restore => {
                    let (r, sw) = saved.take().unwrap();
                    rect = restore_rect(r, sw, works[mon], 96, 96);
                }
                other => panic!("unexpected step: {other:?}"),
            }
            visited.push((mon, state_of(false, rect, works[mon], 16)));
        }
        assert_eq!(
            visited,
            [
                (0, State::Snapped(Slot::Right)),
                (1, State::Snapped(Slot::Left)),
                (1, State::Normal),
                (1, State::Snapped(Slot::Right)),
                (0, State::Snapped(Slot::Left)),
                (0, State::Normal),
                (0, State::Snapped(Slot::Right)),
            ]
        );
    }

    #[test]
    fn the_invisible_border_is_added_around_the_target() {
        // a window whose frame is 7 px inside its rectangle on the left, right and bottom (Windows 11 at 100 %)
        let window = [93, 100, 907, 707];
        let frame = [100, 100, 900, 700];
        assert_eq!(with_border([0, 0, 1280, 1032], window, frame), [-7, 0, 1287, 1039]);
    }

    #[test]
    fn moving_to_another_monitor_keeps_the_place_and_fits() {
        let r = [1280, 258, 2560, 774]; // right half, middle
        let moved = move_to(r, MAIN, SIDE);
        assert_eq!(moved[2] - moved[0], 1080, "never wider than the target");
        assert!(moved[0] >= SIDE[0] && moved[2] <= SIDE[2] && moved[1] >= SIDE[1] && moved[3] <= SIDE[3]);
        let small = [100, 100, 500, 400];
        let back = move_to(small, MAIN, MAIN);
        assert_eq!(back, small, "same monitor: same place");
    }
}
