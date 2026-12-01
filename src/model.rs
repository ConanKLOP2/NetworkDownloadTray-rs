//! Pure parts of the diagnostics window: row data, formatting, filter and sort. No Win32 here.
use crate::adapters::{guid_string, Decision, Mode, Row};

pub struct Entry {
    pub id: String,
    pub name: String,
    pub desc: String,
    pub typ: u32,
    pub status: i32,
    pub in_octets: u64,
    pub included: bool,
    pub mode: Mode,
    pub reason: &'static str,
}

impl Entry {
    pub fn new(r: &Row, d: &Decision) -> Entry {
        Entry {
            id: guid_string(&r.guid),
            name: String::from_utf16_lossy(r.name),
            desc: String::from_utf16_lossy(r.desc),
            typ: r.typ,
            status: r.status,
            in_octets: r.in_octets,
            included: d.included,
            mode: d.mode,
            reason: d.reason,
        }
    }
}

pub const COLUMNS: [(&str, i32); 9] = [
    ("Included", 75),
    ("Name", 145),
    ("Mode", 90),
    ("Type", 125),
    ("Status", 90),
    ("Description", 240),
    ("Received bytes", 145),
    ("Reason", 240),
    ("Adapter ID", 285),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    All,
    Included,
    Excluded,
}

impl Filter {
    pub fn from_index(i: isize) -> Filter {
        match i {
            1 => Filter::Included,
            2 => Filter::Excluded,
            _ => Filter::All,
        }
    }

    pub fn matches(self, included: bool) -> bool {
        match self {
            Filter::All => true,
            Filter::Included => included,
            Filter::Excluded => !included,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    pub col: usize,
    pub asc: bool,
}

impl Sort {
    /// Clicking the active column flips the direction; a new column starts ascending.
    pub fn click(cur: Option<Sort>, col: usize) -> Sort {
        match cur {
            Some(s) if s.col == col => Sort { col, asc: !s.asc },
            _ => Sort { col, asc: true },
        }
    }
}

/// `1234567` -> `1,234,567` (like .NET `N0` in the invariant/en-US culture).
pub fn format_bytes(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `NetworkInterfaceType` names for the IANA ifType values .NET reports.
pub fn type_name(t: u32) -> String {
    match t {
        1 => "Other".into(),
        6 => "Ethernet".into(),
        9 => "TokenRing".into(),
        15 => "Fddi".into(),
        23 => "Ppp".into(),
        24 => "Loopback".into(),
        28 => "Slip".into(),
        37 => "Atm".into(),
        62 => "FastEthernetT".into(),
        69 => "FastEthernetFx".into(),
        71 => "Wireless80211".into(),
        94 => "AsymmetricDsl".into(),
        117 => "GigabitEthernet".into(),
        131 => "Tunnel".into(),
        144 => "Ieee1394".into(),
        243 => "Wman".into(),
        244 => "Wwanpp".into(),
        245 => "Wwanpp2".into(),
        _ => "Unknown".into(),
    }
}

pub fn status_name(s: i32) -> &'static str {
    match s {
        1 => "Up",
        2 => "Down",
        3 => "Testing",
        5 => "Dormant",
        6 => "NotPresent",
        7 => "LowerLayerDown",
        _ => "Unknown",
    }
}

pub fn cell(e: &Entry, col: usize) -> String {
    match col {
        0 => (if e.included { "Yes" } else { "No" }).into(),
        1 => e.name.clone(),
        2 => e.mode.as_str().into(),
        3 => type_name(e.typ),
        4 => status_name(e.status).into(),
        5 => e.desc.clone(),
        6 => format_bytes(e.in_octets),
        7 => e.reason.into(),
        8 => e.id.clone(),
        _ => String::new(),
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Num(u64),
    Text(String),
}

fn key(e: &Entry, col: usize) -> Key {
    match col {
        0 => Key::Num(e.included as u64),
        6 => Key::Num(e.in_octets),
        _ => Key::Text(cell(e, col).to_lowercase()),
    }
}

/// Indices of `entries` that pass the filter, in display order. Fills `out` (reused between refreshes).
pub fn build_view(entries: &[Entry], filter: Filter, sort: Option<Sort>, out: &mut Vec<u32>) {
    out.clear();
    out.extend((0..entries.len() as u32).filter(|&i| filter.matches(entries[i as usize].included)));
    if let Some(s) = sort {
        out.sort_by_cached_key(|&i| key(&entries[i as usize], s.col));
        if !s.asc {
            out.reverse();
        }
    }
}

pub fn count_text(entries: &[Entry]) -> String {
    format!(
        "{} included / {} adapters",
        entries.iter().filter(|e| e.included).count(),
        entries.len()
    )
}

/// The single included adapter's description, otherwise `N active adapters` (as in the .NET reader).
pub fn adapter_text(entries: &[Entry]) -> String {
    let mut it = entries.iter().filter(|e| e.included);
    match (it.next(), it.next()) {
        (Some(e), None) => e.desc.clone(),
        (first, _) => {
            let n = first.map_or(0, |_| 2 + it.count());
            format!("{n} active adapters")
        }
    }
}

pub fn speed_text(available: bool, measuring: bool, value: u32) -> String {
    if measuring {
        "Measuring...".into()
    } else if available {
        format!("{value} Mbps")
    } else {
        "Unavailable".into()
    }
}

pub fn live_text(available: bool) -> &'static str {
    if available {
        "LIVE"
    } else {
        "OFFLINE"
    }
}

pub fn copy_text(e: &Entry) -> String {
    format!(
        "{}\r\n{}\r\n{}\r\n{} / {}\r\nMode: {}\r\n{}",
        e.id,
        e.name,
        e.desc,
        type_name(e.typ),
        status_name(e.status),
        e.mode.as_str(),
        e.reason
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, bytes: u64, included: bool) -> Entry {
        Entry {
            id: format!("{{ID-{name}}}"),
            name: name.into(),
            desc: format!("{name} adapter"),
            typ: 6,
            status: 1,
            in_octets: bytes,
            included,
            mode: Mode::Automatic,
            reason: if included { "" } else { "Status is not Up" },
        }
    }

    fn view(es: &[Entry], f: Filter, s: Option<Sort>) -> Vec<u32> {
        let mut v = Vec::new();
        build_view(es, f, s, &mut v);
        v
    }

    #[test]
    fn bytes_get_thousands_separators() {
        assert_eq!(format_bytes(0), "0");
        assert_eq!(format_bytes(999), "999");
        assert_eq!(format_bytes(1000), "1,000");
        assert_eq!(format_bytes(1_234_567), "1,234,567");
        assert_eq!(format_bytes(100_000), "100,000");
        assert_eq!(format_bytes(u64::MAX), "18,446,744,073,709,551,615");
    }

    #[test]
    fn type_and_status_names() {
        assert_eq!(type_name(71), "Wireless80211");
        assert_eq!(type_name(117), "GigabitEthernet");
        assert_eq!(type_name(9999), "Unknown");
        assert_eq!(status_name(1), "Up");
        assert_eq!(status_name(2), "Down");
        assert_eq!(status_name(42), "Unknown");
    }

    #[test]
    fn row_cells_follow_the_column_order() {
        let mut e = entry("Wi-Fi", 1_500, true);
        e.mode = Mode::Include;
        let cells: Vec<String> = (0..COLUMNS.len()).map(|c| cell(&e, c)).collect();
        assert_eq!(
            cells,
            [
                "Yes",
                "Wi-Fi",
                "Include",
                "Ethernet",
                "Up",
                "Wi-Fi adapter",
                "1,500",
                "",
                "{ID-Wi-Fi}"
            ]
        );
        assert_eq!(cell(&e, 99), "");
        assert_eq!(cell(&entry("x", 0, false), 0), "No");
    }

    #[test]
    fn filter_selects_by_inclusion() {
        let es = [
            entry("a", 1, true),
            entry("b", 2, false),
            entry("c", 3, true),
        ];
        assert_eq!(view(&es, Filter::All, None), [0, 1, 2]);
        assert_eq!(view(&es, Filter::Included, None), [0, 2]);
        assert_eq!(view(&es, Filter::Excluded, None), [1]);
        assert_eq!(Filter::from_index(0), Filter::All);
        assert_eq!(Filter::from_index(1), Filter::Included);
        assert_eq!(Filter::from_index(2), Filter::Excluded);
        assert_eq!(Filter::from_index(-1), Filter::All);
    }

    #[test]
    fn sort_orders_text_case_insensitively_and_bytes_numerically() {
        let es = [
            entry("beta", 900, true),
            entry("Alpha", 10_000, false),
            entry("gamma", 50, true),
        ];
        let asc = |col| Some(Sort { col, asc: true });
        assert_eq!(view(&es, Filter::All, asc(1)), [1, 0, 2]);
        assert_eq!(view(&es, Filter::All, asc(6)), [2, 0, 1]);
        assert_eq!(
            view(&es, Filter::All, Some(Sort { col: 6, asc: false })),
            [1, 0, 2]
        );
        assert_eq!(view(&es, Filter::All, asc(0)), [1, 0, 2]);
        assert_eq!(view(&es, Filter::Included, asc(6)), [2, 0]);
    }

    #[test]
    fn clicking_a_header_toggles_the_direction() {
        let a = Sort::click(None, 2);
        assert_eq!(a, Sort { col: 2, asc: true });
        let b = Sort::click(Some(a), 2);
        assert!(!b.asc);
        assert!(Sort::click(Some(b), 3).asc);
    }

    #[test]
    fn view_buffer_is_reused() {
        let es = [entry("a", 1, true)];
        let mut v = vec![7, 8, 9];
        build_view(&es, Filter::All, None, &mut v);
        assert_eq!(v, [0]);
    }

    #[test]
    fn summary_texts() {
        let none: [Entry; 0] = [];
        assert_eq!(adapter_text(&none), "0 active adapters");
        let one = [entry("a", 1, true), entry("b", 1, false)];
        assert_eq!(adapter_text(&one), "a adapter");
        assert_eq!(count_text(&one), "1 included / 2 adapters");
        let two = [
            entry("a", 1, true),
            entry("b", 1, true),
            entry("c", 1, true),
        ];
        assert_eq!(adapter_text(&two), "3 active adapters");
        assert_eq!(adapter_text(&two[..2]), "2 active adapters");
    }

    #[test]
    fn speed_and_live_texts() {
        assert_eq!(speed_text(true, true, 0), "Measuring...");
        assert_eq!(speed_text(true, false, 123), "123 Mbps");
        assert_eq!(speed_text(false, false, 0), "Unavailable");
        assert_eq!(live_text(true), "LIVE");
        assert_eq!(live_text(false), "OFFLINE");
    }

    #[test]
    fn copy_text_lists_the_adapter_details() {
        let mut e = entry("Eth", 5, false);
        e.mode = Mode::Exclude;
        assert_eq!(
            copy_text(&e),
            "{ID-Eth}\r\nEth\r\nEth adapter\r\nEthernet / Up\r\nMode: Exclude\r\nStatus is not Up"
        );
    }
}
