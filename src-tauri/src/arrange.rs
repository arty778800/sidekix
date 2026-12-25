//! v0.8.9: the one layout function. Everything about where the window, the chat panel and the
//! companion sit comes from `arrange`. Rust places the window with it and sends the same numbers
//! to the page, which positions the slot and the panel with them (CSS variables), so the two
//! can't disagree.
//!
//! Coordinates: "logical" px are CSS px inside the window. Screen rectangles are physical px.
//!
//! The anchor is the companion's foot point (bottom-centre of the drawn companion). It stays at
//! the same screen position when the chat opens or closes. By default it sits `SEAT_GAP` above
//! the work-area bottom (the top of the taskbar).

/// The orb slot: 180 px square, 6 px from the window's top when top-anchored.
pub const SLOT: f64 = 180.0;
/// Slot-local y of the companion's foot (the slot's scale origin).
pub const SLOT_FOOT: f64 = 152.0;
/// Slot-local y of the top of the popover trigger (the invisible orb button, 132 px).
pub const TRIGGER_TOP: f64 = 24.0;
/// Idle bob: +-3 px, plus a little for the glow.
pub const BOB: f64 = 4.0;
/// Gap between the companion's resting bottom and the taskbar.
pub const SEAT_GAP: f64 = 3.0;
/// Gap between the panel and the companion.
pub const PANEL_GAP: f64 = 4.0;
/// Side padding around the panel inside the window.
pub const SIDE_PAD: f64 = 8.0;
/// Headroom above the chat panel (panel above the companion) for the companion to rise and peek:
/// the tallest drawn companion is about 166 px above its foot at 100%, scaled by the companion size.
pub fn peek_headroom(z: f64) -> f64 {
    172.0 * z + 10.0
}
/// The panel never gets shorter than this, even on a tiny screen.
/// Compact pill: the shown panel may be as small as a single-bar pill (about 600x60), so the
/// floor is low; the full panel's own minimum (420x520) is enforced by layout.rs / settings.
pub const MIN_PANEL_SHOWN_H: f64 = 52.0;
pub const MIN_PANEL_SHOWN_W: f64 = 280.0;
/// Right-click menu window.
pub const MENU: f64 = 460.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Collapsed,
    /// Companion at the top, panel below it.
    PanelBelow,
    /// Panel above, companion at the bottom (companion on the taskbar).
    PanelAbove,
    Menu,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Input {
    pub kind: Kind,
    /// Companion size factor (1.0 = 100%).
    pub zoom: f64,
    /// Monitor scale factor (physical / logical).
    pub dpi: f64,
    /// Work area, physical px (x, y, w, h).
    pub work: Rect,
    /// The companion's foot on the screen, physical px (centre x, foot y).
    pub foot: (f64, f64),
    /// Panel size the user picked, logical px.
    pub panel_pref: (f64, f64),
}

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    /// Window on the screen, physical px.
    pub window: Rect,
    /// Panel inside the window, logical px.
    pub panel: Option<Rect>,
    /// Foot inside the window, logical px (centre x, foot y).
    pub foot: (f64, f64),
    /// Top of the 180 px slot inside the window, logical px.
    pub slot_top: f64,
}

/// From the foot up to the top of the popover trigger, logical px, at this zoom.
pub fn trigger_above_foot(z: f64) -> f64 {
    (SLOT_FOOT - TRIGGER_TOP) * z
}

/// Volumetric flame aura collapsed window bounds (at 100% scale: 320x320 CSS px).
/// Foot sits 244 px from top (sphere center at 196 px -> 4.08R headroom) and 76 px above
/// bottom (sphere center 124 px from bottom -> 2.58R), so the icy-blue lower corona never clips.
pub const AURA_W: f64 = 320.0;
pub const AURA_ABOVE_FOOT: f64 = 244.0;
pub const AURA_BELOW_FOOT: f64 = 76.0;

/// Room kept above the foot inside the window (PanelBelow), logical px.
fn above_foot(z: f64) -> f64 {
    (SLOT_FOOT + BOB) * z
}

/// Room kept above the foot for the collapsed companion window (with volumetric flame headroom).
pub fn collapsed_above_foot(z: f64) -> f64 {
    AURA_ABOVE_FOOT * z
}

/// Room kept below the foot inside the window, logical px. The window may hang over the
/// taskbar here: it is transparent and click-through outside the companion.
pub fn below_foot(z: f64) -> f64 {
    AURA_BELOW_FOOT * z
}

pub fn arrange(input: Input) -> Layout {
    let z = input.zoom.clamp(0.5, 2.0);
    let dpi = if input.dpi > 0.0 { input.dpi } else { 1.0 };
    let work_w = input.work.w / dpi;
    let work_top = input.work.y;
    let work_bottom = input.work.y + input.work.h;
    let (foot_sx, foot_sy) = input.foot;

    let companion_w = (SLOT + 2.0 * BOB) * z + 4.0;
    let (pref_w, pref_h) = input.panel_pref;

    let (win_w, win_h, foot_y, panel) = match input.kind {
        Kind::Collapsed => {
            let w = companion_w.max(AURA_W * z);
            let above = collapsed_above_foot(z);
            let h = above + below_foot(z);
            (w, h, above, None)
        }
        Kind::Menu => {
            let side = MENU.max(companion_w);
            // The slot is centred in the menu window; the foot is 62 below the slot centre.
            (side, side, side / 2.0 + (SLOT_FOOT - SLOT / 2.0), None)
        }
        Kind::PanelAbove => {
            let pw = pref_w.min((work_w - 2.0 * SIDE_PAD).max(MIN_PANEL_SHOWN_W)).max(MIN_PANEL_SHOWN_W);
            let w = (pw + 2.0 * SIDE_PAD).max(companion_w);
            // Panel bottom sits just above the trigger top.
            let panel_bottom_to_foot = trigger_above_foot(z) + PANEL_GAP;
            // Room above the foot down to the work-area top.
            let room_above = (foot_sy - work_top) / dpi;
            // Keep the panel usable on short screens: headroom gives way before the panel drops under its minimum.
            let head = peek_headroom(z).min((room_above - panel_bottom_to_foot - MIN_PANEL_SHOWN_H).max(0.0));
            let avail = room_above - panel_bottom_to_foot - head;
            let ph = pref_h.min(avail).max(MIN_PANEL_SHOWN_H.min(avail.max(0.0)));
            let foot_y = head + ph + panel_bottom_to_foot;
            let h = foot_y + below_foot(z);
            let panel = Rect { x: (w - pw) / 2.0, y: head, w: pw, h: ph };
            (w, h, foot_y, Some(panel))
        }
        Kind::PanelBelow => {
            let pw = pref_w.min((work_w - 2.0 * SIDE_PAD).max(MIN_PANEL_SHOWN_W)).max(MIN_PANEL_SHOWN_W);
            let w = (pw + 2.0 * SIDE_PAD).max(companion_w);
            let foot_y = above_foot(z);
            // Panel top just below the trigger bottom (trigger bottom = foot + 4 * z).
            let panel_top = foot_y.max(foot_y + 4.0 * z) + PANEL_GAP;
            let room_below = (work_bottom - foot_sy) / dpi;
            let avail = room_below - (panel_top - foot_y) - SIDE_PAD;
            let ph = pref_h.min(avail).max(MIN_PANEL_SHOWN_H.min(avail.max(0.0)));
            let h = panel_top + ph + SIDE_PAD;
            let panel = Rect { x: (w - pw) / 2.0, y: panel_top, w: pw, h: ph };
            (w, h, foot_y, Some(panel))
        }
    };

    let win_w_px = (win_w * dpi).round();
    let win_h_px = (win_h * dpi).round();
    let mut x = (foot_sx - win_w_px / 2.0).round();
    let mut y = (foot_sy - foot_y * dpi).round();

    // Sides: keep the window inside the work area.
    let (wl, wr) = (input.work.x, input.work.x + input.work.w);
    if win_w_px <= input.work.w {
        x = x.clamp(wl, wr - win_w_px);
    } else {
        x = wl;
    }
    // Top: never above the work-area top. The bottom may hang over the taskbar (transparent).
    if y < work_top {
        y = work_top;
    }
    // Collapsed: the foot itself must not go below its seat.
    if input.kind == Kind::Collapsed {
        let seat = work_bottom - SEAT_GAP * dpi;
        if y + foot_y * dpi > seat {
            y = (seat - foot_y * dpi).round();
        }
    }

    Layout {
        window: Rect { x, y, w: win_w_px, h: win_h_px },
        panel,
        foot: (win_w / 2.0, foot_y),
        slot_top: foot_y - SLOT_FOOT,
    }
}

/// Screen y (physical) of the default seat: the foot rests `SEAT_GAP` above the taskbar.
pub fn seat_foot_y(work: Rect, dpi: f64) -> f64 {
    work.y + work.h - SEAT_GAP * dpi
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Rect = Rect { x: 0.0, y: 0.0, w: 2560.0, h: 1032.0 };

    fn input(kind: Kind, zoom: f64, foot_y: f64) -> Input {
        Input { kind, zoom, dpi: 1.0, work: WORK, foot: (1400.0, foot_y), panel_pref: (778.0, 660.0) }
    }

    #[test]
    fn collapsed_companion_sits_on_the_taskbar_at_every_scale() {
        for pct in [50.0, 100.0, 140.0, 200.0] {
            let z = pct / 100.0;
            let seat = seat_foot_y(WORK, 1.0);
            let l = arrange(input(Kind::Collapsed, z, seat));
            let foot_screen = l.window.y + l.foot.1;
            assert!((foot_screen - seat).abs() <= 1.0, "scale {pct}: foot {foot_screen} seat {seat}");
            assert!((WORK.h - SEAT_GAP - foot_screen).abs() <= 1.0);
            // The slot's scale origin is the foot.
            assert!((l.slot_top + SLOT_FOOT - l.foot.1).abs() < 1e-9);
        }
    }

    #[test]
    fn collapsed_is_pulled_down_to_the_seat_if_it_hangs_below() {
        let l = arrange(input(Kind::Collapsed, 1.4, 1200.0));
        let foot_screen = l.window.y + l.foot.1;
        assert!((foot_screen - seat_foot_y(WORK, 1.0)).abs() <= 1.0);
    }

    #[test]
    fn panel_above_starts_at_the_window_top_and_the_foot_stays_put() {
        for pct in [50.0, 100.0, 140.0, 200.0] {
            let z = pct / 100.0;
            let seat = seat_foot_y(WORK, 1.0);
            let l = arrange(input(Kind::PanelAbove, z, seat));
            let panel = l.panel.expect("panel");
            assert_eq!(panel.y, peek_headroom(z), "scale {pct}");
            assert!(l.window.y >= 0.0);
            // Foot unchanged on screen.
            assert!((l.window.y + l.foot.1 - seat).abs() <= 1.0, "scale {pct}");
            // Panel bottom is above the trigger top.
            let trigger_top = l.foot.1 - trigger_above_foot(z);
            assert!(panel.y + panel.h <= trigger_top - PANEL_GAP + 0.01, "scale {pct}");
            // Panel fits in the window.
            assert!(panel.y + panel.h <= l.window.h);
            assert!(panel.x >= 0.0 && panel.x + panel.w <= l.window.w + 0.01);
        }
    }

    #[test]
    fn panel_above_shrinks_to_fit_but_keeps_a_usable_height() {
        let small = Rect { x: 0.0, y: 0.0, w: 1280.0, h: 600.0 };
        let seat = seat_foot_y(small, 1.0);
        let mut i = input(Kind::PanelAbove, 2.0, seat);
        i.work = small;
        let l = arrange(i);
        let panel = l.panel.unwrap();
        assert!(panel.h < 660.0);
        assert!(panel.h >= MIN_PANEL_SHOWN_H - 0.01);
        assert!(l.window.y >= 0.0);
    }

    #[test]
    fn panel_below_keeps_the_foot_and_starts_under_the_companion() {
        for pct in [50.0, 100.0, 140.0, 200.0] {
            let z = pct / 100.0;
            let l = arrange(input(Kind::PanelBelow, z, 420.0));
            let panel = l.panel.unwrap();
            assert!((l.window.y + l.foot.1 - 420.0).abs() <= 1.0, "scale {pct}");
            assert!(panel.y >= l.foot.1 + 4.0 * z + PANEL_GAP - 0.01);
            assert!(panel.y + panel.h <= l.window.h);
        }
    }

    #[test]
    fn panel_above_leaves_room_for_the_full_companion_above_the_panel() {
        for pct in [50.0, 100.0, 140.0, 200.0] {
            let z = pct / 100.0;
            let seat = seat_foot_y(WORK, 1.0);
            let l = arrange(input(Kind::PanelAbove, z, seat));
            let panel = l.panel.unwrap();
            // Tallest companion is ~166 px above the foot at 100%.
            assert!(panel.y >= 166.0 * z, "scale {pct}: headroom {}", panel.y);
            assert!(panel.y + panel.h <= l.window.h);
        }
    }

    #[test]
    fn panel_below_has_room_above_it_for_the_companion() {
        for pct in [50.0, 100.0, 140.0, 200.0] {
            let z = pct / 100.0;
            let l = arrange(input(Kind::PanelBelow, z, 420.0));
            let panel = l.panel.unwrap();
            assert!(panel.y >= 150.0 * z, "scale {pct}: room above panel {}", panel.y);
        }
    }

    #[test]
    fn dpi_scales_the_window_rect() {
        let mut i = input(Kind::Collapsed, 1.0, 0.0);
        i.dpi = 1.5;
        i.work = Rect { x: 0.0, y: 0.0, w: 3840.0, h: 1548.0 };
        i.foot = (2000.0, seat_foot_y(i.work, 1.5));
        let l = arrange(i);
        let base = arrange(input(Kind::Collapsed, 1.0, seat_foot_y(WORK, 1.0)));
        assert!((l.window.w - base.window.w * 1.5).abs() <= 1.5);
        assert!((l.window.h - base.window.h * 1.5).abs() <= 1.5);
    }
    #[test]
    fn compact_pill_panel_above_keeps_its_size_and_the_foot() {
        for (pw, ph) in [(600.0, 60.0), (600.0, 120.0), (600.0, 240.0)] {
            for pct in [50.0, 100.0, 150.0, 200.0] {
                let z = pct / 100.0;
                let seat = seat_foot_y(WORK, 1.0);
                let mut i = input(Kind::PanelAbove, z, seat);
                i.panel_pref = (pw, ph);
                let l = arrange(i);
                let panel = l.panel.expect("panel");
                assert_eq!((panel.w, panel.h), (pw, ph), "scale {pct} pill {pw}x{ph}");
                // Foot stays on its seat.
                assert!((l.window.y + l.foot.1 - seat).abs() <= 1.0, "scale {pct}");
                // Full peek headroom above the pill.
                assert_eq!(panel.y, peek_headroom(z), "scale {pct}");
                // Pill bottom is above the trigger top, centred, inside the window.
                let trigger_top = l.foot.1 - trigger_above_foot(z);
                assert!(panel.y + panel.h <= trigger_top - PANEL_GAP + 0.01, "scale {pct}");
                assert!(((panel.x + panel.w / 2.0) - l.window.w / 2.0).abs() <= 0.01);
                assert!(panel.y + panel.h <= l.window.h);
                assert!(l.window.y >= 0.0);
            }
        }
    }

    #[test]
    fn compact_pill_panel_below_keeps_its_size_and_the_foot() {
        for (pw, ph) in [(600.0, 60.0), (600.0, 120.0), (600.0, 240.0)] {
            for pct in [50.0, 100.0, 150.0, 200.0] {
                let z = pct / 100.0;
                let mut i = input(Kind::PanelBelow, z, 420.0);
                i.panel_pref = (pw, ph);
                let l = arrange(i);
                let panel = l.panel.unwrap();
                assert_eq!((panel.w, panel.h), (pw, ph), "scale {pct} pill {pw}x{ph}");
                assert!((l.window.y + l.foot.1 - 420.0).abs() <= 1.0, "scale {pct}");
                assert!(panel.y >= l.foot.1 + 4.0 * z + PANEL_GAP - 0.01, "scale {pct}");
                assert!(panel.y + panel.h <= l.window.h);
            }
        }
    }

    #[test]
    fn compact_pill_grows_to_the_full_panel_around_the_same_foot() {
        let seat = seat_foot_y(WORK, 1.0);
        let mut pill = input(Kind::PanelAbove, 1.5, seat);
        pill.panel_pref = (600.0, 60.0);
        let mut full = input(Kind::PanelAbove, 1.5, seat);
        full.panel_pref = (897.0, 520.0);
        let a = arrange(pill);
        let b = arrange(full);
        assert!((a.window.y + a.foot.1 - seat).abs() <= 1.0);
        assert!((b.window.y + b.foot.1 - seat).abs() <= 1.0);
        assert_eq!((b.panel.unwrap().w, b.panel.unwrap().h), (897.0, 520.0));
    }
}
