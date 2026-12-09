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
    // Two lines of text at 175% are 60 px; 34 logical px was 59.
    let hint = (!compact).then(|| area(m, bottom - d(36), w, d(36)));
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

    fn rects(p: &Plan) -> Vec<(&'static str, Option<[i32; 4]>)> {
        let r = |a: Area| Some([a.x, a.y, a.w, a.h]);
        vec![
            ("title", r(p.title)),
            ("sub", p.sub.and_then(r)),
            ("live", r(p.live)),
            ("speed_panel", r(p.speed_panel)),
            ("cap", p.cap.and_then(r)),
            ("speed", r(p.speed)),
            ("adapter", r(p.adapter)),
            ("count", r(p.count)),
            ("filter", r(p.filter)),
            ("refresh", r(p.refresh)),
            ("copy", r(p.copy)),
            ("list", r(p.list)),
            ("hint", p.hint.and_then(r)),
            ("check_panel", r(p.check_panel)),
            ("check 0", r(p.checks[0])),
            ("check 1", r(p.checks[1])),
            ("check 2", r(p.checks[2])),
            ("path", r(p.path)),
            ("tray", r(p.tray)),
            ("to_tray", r(p.to_tray)),
            ("exit", r(p.exit)),
        ]
    }

    // Pins the design: margins of 24 (12 compact), right-aligned buttons, stacked blocks.
    #[test]
    fn the_full_layout_places_every_control() {
        let want: [(&str, Option<[i32; 4]>); 21] = [
            ("title", Some([24, 24, 828, 32])),
            ("sub", Some([24, 58, 828, 20])),
            ("live", Some([866, 24, 110, 28])),
            ("speed_panel", Some([24, 86, 952, 134])),
            ("cap", Some([34, 92, 932, 18])),
            ("speed", Some([34, 110, 932, 64])),
            ("adapter", Some([34, 174, 932, 40])),
            ("count", Some([24, 230, 551, 28])),
            ("filter", Some([589, 230, 135, 28])),
            ("refresh", Some([730, 230, 120, 28])),
            ("copy", Some([856, 230, 120, 28])),
            ("list", Some([24, 264, 952, 250])),
            ("hint", Some([24, 518, 952, 36])),
            ("check_panel", Some([24, 558, 952, 66])),
            ("check 0", Some([34, 566, 190, 26])),
            ("check 1", Some([232, 566, 220, 26])),
            ("check 2", Some([460, 566, 220, 26])),
            ("path", Some([34, 596, 932, 20])),
            ("tray", Some([24, 642, 672, 34])),
            ("to_tray", Some([728, 642, 150, 34])),
            ("exit", Some([886, 642, 90, 34])),
        ];
        let p = plan(1000, 700, 96, true);
        assert!(!p.compact);
        assert_eq!(rects(&p), want);
        // At 200% everything doubles.
        let doubled = want.map(|(n, r)| (n, r.map(|r| r.map(|v| v * 2))));
        assert_eq!(rects(&plan(2000, 1400, 192, true)), doubled);
    }

    // Narrow too: the checkboxes shrink in proportion.
    #[test]
    fn the_compact_layout_places_every_control() {
        let p = plan(600, 440, 96, true);
        assert!(p.compact);
        assert_eq!(
            rects(&p),
            [
                ("title", Some([12, 12, 452, 32])),
                ("sub", None),
                ("live", Some([478, 12, 110, 28])),
                ("speed_panel", Some([12, 46, 576, 70])),
                ("cap", None),
                ("speed", Some([22, 50, 556, 40])),
                ("adapter", Some([22, 92, 556, 20])),
                ("count", Some([12, 124, 175, 28])),
                ("filter", Some([201, 124, 135, 28])),
                ("refresh", Some([342, 124, 120, 28])),
                ("copy", Some([468, 124, 120, 28])),
                ("list", Some([12, 158, 576, 172])),
                ("hint", None),
                ("check_panel", Some([12, 334, 576, 52])),
                ("check 0", Some([22, 338, 162, 24])),
                ("check 1", Some([192, 338, 188, 24])),
                ("check 2", Some([388, 338, 188, 24])),
                ("path", Some([22, 364, 556, 18])),
                ("tray", Some([12, 394, 296, 34])),
                ("to_tray", Some([340, 394, 150, 34])),
                ("exit", Some([498, 394, 90, 34])),
            ]
        );
    }

    fn inside(a: Area, outer: Area) -> bool {
        a.x >= outer.x
            && a.y >= outer.y
            && a.x + a.w <= outer.x + outer.w
            && a.y + a.h <= outer.y + outer.h
    }

    fn overlap(a: Area, b: Area) -> bool {
        a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
    }

    // Every client size from a small laptop to 1440p, not just the pinned ones.
    #[test]
    fn controls_stay_visible_and_apart_at_every_size() {
        for dpi in [96, 120, 144, 168, 192] {
            for cw in (600..=2560).step_by(16).chain([784, 837]) {
                for ch in 410..=1440 {
                    for panels in [false, true] {
                        let (w, h) = (scale(cw, dpi), scale(ch, dpi));
                        let p = plan(w, h, dpi, panels);
                        let at = || format!("{cw}x{ch}@{dpi} panels={panels}");
                        let controls = [
                            Some(p.title),
                            p.sub,
                            Some(p.live),
                            p.cap,
                            Some(p.speed),
                            Some(p.adapter),
                            Some(p.count),
                            Some(p.filter),
                            Some(p.refresh),
                            Some(p.copy),
                            Some(p.list),
                            p.hint,
                            Some(p.checks[0]),
                            Some(p.checks[1]),
                            Some(p.checks[2]),
                            Some(p.path),
                            Some(p.tray),
                            Some(p.to_tray),
                            Some(p.exit),
                        ];
                        for (i, a) in controls.iter().enumerate() {
                            let Some(a) = *a else { continue };
                            assert!(a.w > 0 && a.h > 0, "{} #{i} is empty: {a:?}", at());
                            assert!(inside(a, area(0, 0, w, h)), "{} #{i}: {a:?}", at());
                            for (j, b) in controls.iter().enumerate().skip(i + 1) {
                                let Some(b) = *b else { continue };
                                assert!(!overlap(a, b), "{} #{i} {a:?} / #{j} {b:?}", at());
                            }
                        }
                        let speed = [p.cap, Some(p.speed), Some(p.adapter)];
                        for a in speed.into_iter().flatten() {
                            assert!(inside(a, p.speed_panel), "{}: {a:?}", at());
                        }
                        for a in p.checks.into_iter().chain([p.path]) {
                            assert!(inside(a, p.check_panel), "{}: {a:?}", at());
                        }
                        assert!(!overlap(p.speed_panel, p.count), "{}", at());
                        assert!(!overlap(p.check_panel, p.list), "{}", at());
                        assert!(!overlap(p.check_panel, p.tray), "{}", at());
                    }
                }
            }
        }
    }

    #[test]
    fn compact_starts_below_the_height_that_fits_the_full_list() {
        assert!(!plan(1000, 590, 96, true).compact);
        assert!(plan(1000, 589, 96, true).compact);
    }

    #[test]
    fn logical_widths_round_to_the_nearest_unit() {
        assert_eq!(logical(100, 144), 67);
        assert_eq!(logical(1, 144), 1);
        assert_eq!(logical(101, 144), 67);
        assert_eq!(logical(333, 96), 333);
    }
}
