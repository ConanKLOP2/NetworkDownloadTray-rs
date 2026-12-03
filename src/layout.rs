//! Pure geometry of the diagnostics window: initial size, control rectangles and column widths.
use crate::model::COLUMNS;

pub const COLS: usize = COLUMNS.len();
/// Display order (indices into `COLUMNS`): Reason comes before the byte counter so it is visible at the
/// default size.
pub const COLUMN_ORDER: [i32; COLS] = [0, 1, 2, 3, 4, 5, 7, 6, 8];
/// Columns that share the spare list width, with their weights: Name, Description, Reason.
const FLEX: [(usize, i32); 3] = [(1, 2), (5, 3), (7, 2)];

const DEFAULT_W: i32 = 1100;
const DEFAULT_H: i32 = 760;
/// Below this logical list height the header, speed block and footer are compacted.
const MIN_FULL_LIST: i32 = 140;
const FULL_FIXED: i32 = 450;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

fn area(x: i32, y: i32, w: i32, h: i32) -> Area {
    Area {
        x,
        y,
        w: w.max(0),
        h: h.max(0),
    }
}

fn scale(v: i32, dpi: i32) -> i32 {
    v * dpi / 96
}

/// Opening rectangle: the default size at `dpi`, limited to and centred in the work area.
pub fn initial_rect(work: Area, dpi: i32) -> Area {
    let w = scale(DEFAULT_W, dpi).min(work.w);
    let h = scale(DEFAULT_H, dpi).min(work.h);
    area(work.x + (work.w - w) / 2, work.y + (work.h - h) / 2, w, h)
}

/// Rectangles (client pixels) of every control. A `None` control is hidden to leave room for the list.
#[derive(Debug)]
pub struct Plan {
    pub compact: bool,
    pub title: Area,
    pub sub: Option<Area>,
    pub live: Area,
    pub speed_panel: Area,
    pub cap: Option<Area>,
    pub speed: Area,
    pub adapter: Area,
    pub count: Area,
    pub filter: Area,
    pub refresh: Area,
    pub copy: Area,
    pub list: Area,
    pub hint: Option<Area>,
    pub check_panel: Area,
    pub checks: [Area; 3],
    pub path: Area,
    pub tray: Area,
    pub to_tray: Area,
    pub exit: Area,
}

/// `cw` x `ch` is the client size in pixels. With `panels` the speed block and the checkboxes are
/// inset to sit inside a painted panel.
pub fn plan(cw: i32, ch: i32, dpi: i32, panels: bool) -> Plan {
    let d = |v: i32| scale(v, dpi);
    // The full layout leaves `height - FULL_FIXED` (logical) for the list.
    let compact = ch < d(FULL_FIXED + MIN_FULL_LIST);
    let pick = |full: i32, small: i32| d(if compact { small } else { full });
    let m = pick(24, 12);
    let w = cw - 2 * m;
    let inner = if panels { d(10) } else { 0 };

    let title = area(m, m, w - d(124), d(32));
    let sub = (!compact).then(|| area(m, m + d(34), w - d(124), d(20)));
    let live = area(cw - m - d(110), m, d(110), d(28));

    let y = m + pick(68, 40);
    let speed_panel = area(m, y - d(6), w, pick(134, 70));
    let (cap, speed, adapter) = if compact {
        (
            None,
            area(m + inner, y - d(2), w - 2 * inner, d(40)),
            area(m + inner, y + d(40), w - 2 * inner, d(20)),
        )
    } else {
        (
            Some(area(m + inner, y, w - 2 * inner, d(18))),
            area(m + inner, y + d(18), w - 2 * inner, d(64)),
            area(m + inner, y + d(82), w - 2 * inner, d(40)),
        )
    };
    let top = y + pick(138, 72);

    let by = ch - m - d(34);
    let tray = area(m, by, w - d(280), d(34));
    let exit = area(cw - m - d(90), by, d(90), d(34));
    let to_tray = area(exit.x - d(8) - d(150), by, d(150), d(34));
    let sy = by - pick(76, 56);
    let check_panel = area(m, sy - pick(8, 4), w, pick(66, 52));
    // Narrow windows shrink the checkboxes instead of pushing the last one outside.
    let wanted = [d(190), d(220), d(220)];
    let room = (w - 2 * inner - 2 * d(8)).max(0);
    let total: i32 = wanted.iter().sum();
    let mut x = m + inner;
    let checks = wanted.map(|c| {
        let c = if total > room { c * room / total } else { c };
        let a = area(x, sy, c, pick(26, 24));
        x += c + d(8);
        a
    });
    let path = area(m + inner, sy + pick(30, 26), w - 2 * inner, pick(20, 18));

    let bottom = sy - pick(12, 8);
    let (bw, gap, fw) = (d(120), d(6), d(135));
    let right = m + w;
    let copy = area(right - bw, top, bw, d(28));
    let refresh = area(copy.x - gap - bw, top, bw, d(28));
    let filter = area(refresh.x - gap - fw, top, fw, d(28));
    let count = area(m, top, filter.x - gap - d(8) - m, d(28));
    let hint_h = pick(40, 0);
    let list = area(m, top + d(34), w, bottom - top - d(34) - hint_h);
    let hint = (!compact).then(|| area(m, bottom - d(34), w, d(34)));
    Plan {
        compact,
        title,
        sub,
        live,
        speed_panel,
        cap,
        speed,
        adapter,
        count,
        filter,
        refresh,
        copy,
        list,
        hint,
        check_panel,
        checks,
        path,
        tray,
        to_tray,
        exit,
    }
}

/// Column widths in pixels. `user` holds logical widths the user chose; the other columns start at
/// their defaults and the flexible ones among them absorb any width left in a `avail` pixel list.
pub fn fit_columns(avail: i32, dpi: i32, user: &[Option<i32>; COLS]) -> [i32; COLS] {
    let mut w: [i32; COLS] = core::array::from_fn(|i| scale(user[i].unwrap_or(COLUMNS[i].1), dpi));
    let spare = avail - w.iter().sum::<i32>();
    let free = || FLEX.iter().filter(|(i, _)| user[*i].is_none());
    let total: i32 = free().map(|(_, weight)| weight).sum();
    if spare > 0 && total > 0 {
        let mut left = spare;
        let mut weights = total;
        for &(i, weight) in free() {
            let share = left * weight / weights;
            w[i] += share;
            left -= share;
            weights -= weight;
        }
    }
    w
}

/// The logical (96 DPI) width of a column the user left `px` wide at `dpi`.
pub fn logical(px: i32, dpi: i32) -> i32 {
    (px * 96 + dpi / 2) / dpi
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: [Option<i32>; COLS] = [None; COLS];

    #[test]
    fn column_order_is_a_permutation_with_reason_before_the_counter() {
        let mut sorted = COLUMN_ORDER;
        sorted.sort_unstable();
        assert_eq!(sorted, core::array::from_fn(|i| i as i32));
        // Reason ends inside the list of a default 1100 px window.
        let shown: i32 = COLUMN_ORDER[..7]
            .iter()
            .map(|&i| COLUMNS[i as usize].1)
            .sum();
        assert!(shown <= 1015, "{shown}");
    }

    #[test]
    fn spare_width_goes_to_the_flexible_columns() {
        let base: i32 = COLUMNS.iter().map(|c| c.1).sum();
        let narrow = fit_columns(500, 96, &NONE);
        assert_eq!(narrow.iter().sum::<i32>(), base, "never below the defaults");
        for avail in [base + 1, base + 500, base + 501] {
            let w = fit_columns(avail, 96, &NONE);
            assert_eq!(w.iter().sum::<i32>(), avail);
            for (i, (_, def)) in COLUMNS.iter().enumerate() {
                let flex = FLEX.iter().any(|f| f.0 == i);
                assert!(if flex { w[i] >= *def } else { w[i] == *def }, "{i}");
            }
        }
    }

    #[test]
    fn user_widths_are_kept_and_scale_with_the_dpi() {
        let mut user = NONE;
        user[1] = Some(logical(333, 96));
        user[8] = Some(logical(150, 144));
        assert_eq!((user[1], user[8]), (Some(333), Some(100)));
        let at150 = fit_columns(3000, 144, &user);
        assert_eq!((at150[1], at150[8]), (499, 150));
        assert_eq!(at150.iter().sum::<i32>(), 3000, "the others still fill");
        // Going to another DPI and back does not drift.
        let back = fit_columns(3000, 96, &user);
        assert_eq!((back[1], back[8]), (333, 100));
        // With every flexible column chosen by the user nothing is stretched.
        user[5] = Some(10);
        user[7] = Some(10);
        assert_eq!(fit_columns(3000, 96, &user)[1], 333);
    }

    #[test]
    fn the_window_opens_inside_the_work_area() {
        let work = |w, h| Area { x: 0, y: 0, w, h };
        // 1920x1080 at 150% with a 72 px taskbar.
        let r = initial_rect(work(1920, 1008), 144);
        assert_eq!((r.w, r.h, r.x, r.y), (1650, 1008, 135, 0));
        let r = initial_rect(
            Area {
                x: -1920,
                y: 40,
                w: 1920,
                h: 1040,
            },
            96,
        );
        assert_eq!((r.w, r.h, r.x, r.y), (1100, 760, -1510, 180));
        let r = initial_rect(work(800, 600), 192);
        assert_eq!((r.w, r.h, r.x, r.y), (800, 600, 0, 0));
    }

    #[test]
    fn the_list_never_collapses_on_small_screens() {
        // Client sizes in logical px: 1080p at 175%/200%, 768p and 720p at 150%.
        for (cw, ch) in [(1080, 538), (944, 461), (895, 440), (837, 410)] {
            for dpi in [96, 144, 192] {
                let p = plan(scale(cw, dpi), scale(ch, dpi), dpi, true);
                assert!(p.compact && p.hint.is_none() && p.sub.is_none());
                assert!(p.list.h >= scale(110, dpi), "{cw}x{ch}@{dpi}: {:?}", p.list);
                assert!(p.list.y + p.list.h <= p.check_panel.y);
                assert!(p.check_panel.y + p.check_panel.h <= p.tray.y);
                assert!(p.speed_panel.y + p.speed_panel.h <= p.count.y);
                assert!(p.checks[2].x + p.checks[2].w <= scale(cw, dpi));
            }
        }
    }

    #[test]
    fn the_full_layout_is_used_when_there_is_room() {
        // The .NET minimum size (800x650 outer) and the default size.
        for (cw, ch) in [(784, 611), (1084, 721)] {
            let p = plan(cw, ch, 96, false);
            assert_eq!(p.checks[0].x, p.tray.x, "no inset without panels");
            assert!(!p.compact);
            assert_eq!(p.list.h, ch - FULL_FIXED);
            let hint = p.hint.unwrap();
            assert!(p.list.y + p.list.h <= hint.y && hint.y + hint.h <= p.check_panel.y);
            assert!(p.check_panel.y + p.check_panel.h <= p.tray.y);
            assert!(p.count.w > 0);
        }
    }
}
