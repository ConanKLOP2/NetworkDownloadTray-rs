use core::mem::{offset_of, size_of};
use core::ptr::{null, null_mut, read_unaligned};
use core::sync::atomic::{AtomicPtr, AtomicU32, Ordering};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    CancelMibChangeNotify2, FreeMibTable, GetIfEntry2, GetIfTable2, NotifyIpInterfaceChange,
    MIB_IF_ROW2, MIB_IF_TABLE2, MIB_IPINTERFACE_ROW,
};
use windows_sys::Win32::Networking::WinSock::AF_UNSPEC;

const ROWS: usize = 8;
const STRIDE: usize = 1352;
const GUID_OFF: usize = 12;
const ALIAS_OFF: usize = 28;
const DESC_OFF: usize = 542;
const TYPE_OFF: usize = 1128;
const STATUS_OFF: usize = 1156;
const INOCTETS_OFF: usize = 1208;

// A wrong constant above must not compile: they mirror the system structures.
const _: () = {
    assert!(offset_of!(MIB_IF_TABLE2, Table) == ROWS);
    assert!(size_of::<MIB_IF_ROW2>() == STRIDE);
    assert!(offset_of!(MIB_IF_ROW2, InterfaceLuid) == 0);
    assert!(offset_of!(MIB_IF_ROW2, InterfaceGuid) == GUID_OFF);
    assert!(offset_of!(MIB_IF_ROW2, Alias) == ALIAS_OFF);
    assert!(offset_of!(MIB_IF_ROW2, Description) == DESC_OFF);
    assert!(offset_of!(MIB_IF_ROW2, Type) == TYPE_OFF);
    assert!(offset_of!(MIB_IF_ROW2, OperStatus) == STATUS_OFF);
    assert!(offset_of!(MIB_IF_ROW2, InOctets) == INOCTETS_OFF);
};

pub const STATUS_UP: i32 = 1;
const TYPE_ETHERNET: u32 = 6;
const TYPE_FAST_ETHERNET_T: u32 = 62;
const TYPE_GIGABIT_ETHERNET: u32 = 117;
const TYPE_WIRELESS80211: u32 = 71;

const MARKERS: [&[u8]; 15] = [
    b"virtual",
    b"wan miniport",
    b"wfp",
    b"filter",
    b"qos packet scheduler",
    b"network monitor",
    b"wi-fi direct",
    b"loopback",
    b"bluetooth",
    b"kernel debug",
    b"vmware",
    b"virtualbox",
    b"hyper-v",
    b"tap-windows",
    b"wireguard",
];

/// One native row, borrowed from the table for the duration of the callback (no allocation).
pub struct Row<'a> {
    pub luid: u64,
    pub guid: [u8; 16],
    pub name: &'a [u16],
    pub desc: &'a [u16],
    pub typ: u32,
    pub status: i32,
    pub in_octets: u64,
}

/// `{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}` (uppercase, braces) from the GUID's in-memory layout.
pub fn guid_string(g: &[u8; 16]) -> String {
    let d1 = u32::from_le_bytes([g[0], g[1], g[2], g[3]]);
    let d2 = u16::from_le_bytes([g[4], g[5]]);
    let d3 = u16::from_le_bytes([g[6], g[7]]);
    format!(
        "{{{d1:08X}-{d2:04X}-{d3:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        g[8], g[9], g[10], g[11], g[12], g[13], g[14], g[15]
    )
}

unsafe fn wide_slice<'a>(p: *const u8, max: usize) -> &'a [u16] {
    let p = p as *const u16;
    let mut n = 0;
    while n < max && read_unaligned(p.add(n)) != 0 {
        n += 1;
    }
    core::slice::from_raw_parts(p, n)
}

/// Calls `f` for every row of one `GetIfTable2` snapshot. Returns false if the read failed.
pub unsafe fn for_each_row(mut f: impl FnMut(&Row)) -> bool {
    let mut table: *mut MIB_IF_TABLE2 = null_mut();
    if GetIfTable2(&mut table) != 0 || table.is_null() {
        return false;
    }
    walk_table(table as *const u8, &mut f);
    FreeMibTable(table as *const _);
    true
}

/// Reads the rows of a `MIB_IF_TABLE2` at `base`.
unsafe fn walk_table(base: *const u8, f: &mut impl FnMut(&Row)) {
    let n = read_unaligned(base as *const u32) as usize;
    for i in 0..n {
        let row = base.add(ROWS + i * STRIDE);
        f(&Row {
            luid: read_unaligned(row as *const u64),
            guid: read_unaligned(row.add(GUID_OFF) as *const [u8; 16]),
            name: wide_slice(row.add(ALIAS_OFF), 256),
            desc: wide_slice(row.add(DESC_OFF), 256),
            typ: read_unaligned(row.add(TYPE_OFF) as *const u32),
            status: read_unaligned(row.add(STATUS_OFF) as *const i32),
            in_octets: read_unaligned(row.add(INOCTETS_OFF) as *const u64),
        });
    }
}

/// One adapter polled by Luid (`GetIfEntry2`).
pub struct Entry {
    pub guid: [u8; 16],
    pub status: i32,
    pub in_octets: u64,
}

/// Native counter source of the provider; a fake implements it in tests.
pub trait Native {
    /// One full table snapshot; false when the read failed.
    fn full(&mut self, f: impl FnMut(&Row)) -> bool;
    /// One adapter by Luid; `None` on any error.
    fn entry(&mut self, luid: u64) -> Option<Entry>;
    /// Bumped (from any thread) whenever the adapter set may have changed.
    fn generation(&self) -> u32;
}

static NET_GENERATION: AtomicU32 = AtomicU32::new(0);
static NOTIFY_HANDLE: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(null_mut());

// Runs on an OS thread: only touches an atomic.
unsafe extern "system" fn on_interface_change(
    _: *const core::ffi::c_void,
    _: *const MIB_IPINTERFACE_ROW,
    _: i32,
) {
    NET_GENERATION.fetch_add(1, Ordering::Relaxed);
}

/// Starts the interface-change notification (no thread of ours); a failure only costs the early refresh.
pub fn watch_changes() {
    let mut h: *mut core::ffi::c_void = null_mut();
    let ok = unsafe {
        NotifyIpInterfaceChange(AF_UNSPEC, Some(on_interface_change), null(), false, &mut h) == 0
    };
    if ok {
        NOTIFY_HANDLE.store(h, Ordering::Release);
    } else {
        crate::applog::error("Watch network changes", "NotifyIpInterfaceChange failed");
    }
}

pub fn unwatch_changes() {
    let h = NOTIFY_HANDLE.swap(null_mut(), Ordering::AcqRel);
    if !h.is_null() {
        unsafe { CancelMibChangeNotify2(h) };
    }
}

/// Real `GetIfTable2` / `GetIfEntry2` reader; the row buffer is reused (8-byte aligned).
pub struct SystemNative {
    row: [u64; STRIDE / 8],
}

impl SystemNative {
    pub const fn new() -> Self {
        SystemNative {
            row: [0; STRIDE / 8],
        }
    }
}

impl Native for SystemNative {
    fn full(&mut self, f: impl FnMut(&Row)) -> bool {
        unsafe { for_each_row(f) }
    }

    fn entry(&mut self, luid: u64) -> Option<Entry> {
        self.row = [0; STRIDE / 8];
        self.row[0] = luid;
        let p = self.row.as_mut_ptr() as *mut u8;
        unsafe {
            if GetIfEntry2(p as *mut MIB_IF_ROW2) != 0 {
                return None;
            }
            Some(Entry {
                guid: read_unaligned(p.add(GUID_OFF) as *const [u8; 16]),
                status: read_unaligned(p.add(STATUS_OFF) as *const i32),
                in_octets: read_unaligned(p.add(INOCTETS_OFF) as *const u64),
            })
        }
    }

    fn generation(&self) -> u32 {
        NET_GENERATION.load(Ordering::Relaxed)
    }
}

/// Case-insensitive (ASCII) marker search over `name + " " + description`, without a buffer.
fn is_virtual(name: &[u16], desc: &[u16]) -> bool {
    let nl = name.len();
    let len = nl + 1 + desc.len();
    let at = |i: usize| {
        let c = if i < nl {
            name[i]
        } else if i == nl {
            b' ' as u16
        } else {
            desc[i - nl - 1]
        };
        if (b'A' as u16..=b'Z' as u16).contains(&c) {
            c + 32
        } else {
            c
        }
    };
    MARKERS.iter().any(|m| {
        m.len() <= len
            && (0..=len - m.len())
                .any(|i| m.iter().enumerate().all(|(j, &mc)| at(i + j) == mc as u16))
    })
}

/// Port of the .NET `AdapterFilter.GetExclusionReason`; empty string means included.
fn filter_reason(
    name: &[u16],
    desc: &[u16],
    typ: u32,
    status: i32,
    user_override: Option<bool>,
) -> &'static str {
    if status != STATUS_UP {
        return "Status is not Up";
    }
    if let Some(forced) = user_override {
        return if forced { "" } else { "Excluded by user" };
    }
    if !matches!(
        typ,
        TYPE_ETHERNET | TYPE_FAST_ETHERNET_T | TYPE_GIGABIT_ETHERNET | TYPE_WIRELESS80211
    ) {
        return "Interface type excluded";
    }
    if is_virtual(name, desc) {
        "Virtual/filter interface (heuristic)"
    } else {
        ""
    }
}

/// Parses `{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}` (braces optional, any case) into the native GUID layout.
fn parse_guid(s: &str) -> Option<[u8; 16]> {
    let s = s
        .strip_prefix('{')
        .map_or(s, |t| t.strip_suffix('}').unwrap_or(t));
    let b = s.as_bytes();
    if b.len() != 36 || [8, 13, 18, 23].iter().any(|&i| b[i] != b'-') {
        return None;
    }
    let hex: Vec<u8> = b.iter().filter(|&&c| c != b'-').copied().collect();
    if hex.len() != 32 {
        return None;
    }
    let mut v = [0u8; 16];
    for (i, o) in v.iter_mut().enumerate() {
        let d = |c: u8| (c as char).to_digit(16);
        *o = (d(hex[2 * i])? * 16 + d(hex[2 * i + 1])?) as u8;
    }
    v[..4].reverse();
    v[4..6].reverse();
    v[6..8].reverse();
    Some(v)
}

/// User include/exclude choices keyed by adapter GUID.
pub struct Overrides(Vec<([u8; 16], bool)>);

impl Overrides {
    pub const fn new() -> Self {
        Overrides(Vec::new())
    }

    /// Keys other than the canonical `{UPPER}` GUID string are dropped: the .NET app matches them exactly,
    /// so the window and the file always agree.
    pub fn from_settings(map: &std::collections::BTreeMap<String, bool>) -> Self {
        Overrides(
            map.iter()
                .filter_map(|(k, &v)| {
                    parse_guid(k)
                        .filter(|g| guid_string(g) == *k)
                        .map(|g| (g, v))
                })
                .collect(),
        )
    }

    pub fn get(&self, guid: &[u8; 16]) -> Option<bool> {
        self.0.iter().find(|(g, _)| g == guid).map(|&(_, v)| v)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Automatic,
    Include,
    Exclude,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Automatic => "Automatic",
            Mode::Include => "Include",
            Mode::Exclude => "Exclude",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decision {
    pub included: bool,
    /// Empty when included.
    pub reason: &'static str,
    pub mode: Mode,
}

/// Port of the per-adapter step of .NET `NetworkSpeedReader.Build` (no allocation).
pub fn decide(row: &Row, overrides: &Overrides) -> Decision {
    let forced = overrides.get(&row.guid);
    let reason = filter_reason(row.name, row.desc, row.typ, row.status, forced);
    Decision {
        included: reason.is_empty(),
        reason,
        mode: match forced {
            Some(true) => Mode::Include,
            Some(false) => Mode::Exclude,
            None => Mode::Automatic,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn reason(name: &str, desc: &str, typ: u32, status: i32, o: Option<bool>) -> &'static str {
        filter_reason(&w(name), &w(desc), typ, status, o)
    }

    #[test]
    fn physical_adapters_are_included() {
        assert_eq!(
            reason("Ethernet", "Intel(R) Ethernet Connection", 6, 1, None),
            ""
        );
        assert_eq!(reason("Wi-Fi", "Intel(R) Wi-Fi 6 AX201", 71, 1, None), "");
        assert_eq!(reason("Eth", "Realtek", 62, 1, None), "");
        assert_eq!(reason("Eth", "Realtek", 117, 1, None), "");
    }

    #[test]
    fn not_up_is_excluded_even_when_forced() {
        assert_eq!(reason("Ethernet", "NIC", 6, 2, None), "Status is not Up");
        assert_eq!(
            reason("Ethernet", "NIC", 6, 2, Some(true)),
            "Status is not Up"
        );
    }

    #[test]
    fn loopback_and_tunnel_types_are_excluded() {
        assert_eq!(
            reason("Loop", "NIC", 24, 1, None),
            "Interface type excluded"
        );
        assert_eq!(
            reason("Tun", "NIC", 131, 1, None),
            "Interface type excluded"
        );
        assert_eq!(reason("PPP", "NIC", 23, 1, None), "Interface type excluded");
    }

    #[test]
    fn virtual_markers_are_matched_case_insensitively() {
        let heuristic = "Virtual/filter interface (heuristic)";
        assert_eq!(
            reason(
                "vEthernet (Default Switch)",
                "Hyper-V Virtual Ethernet Adapter",
                6,
                1,
                None
            ),
            heuristic
        );
        assert_eq!(
            reason("Ethernet 2", "VMWARE Network Adapter", 6, 1, None),
            heuristic
        );
        assert_eq!(
            reason(
                "Ethernet",
                "Realtek PCIe GbE Family Controller-WFP Native MAC Layer LightWeight Filter-0000",
                6,
                1,
                None
            ),
            heuristic
        );
        assert_eq!(
            reason(
                "Local Area Connection* 1",
                "Microsoft Wi-Fi Direct Virtual Adapter",
                71,
                1,
                None
            ),
            heuristic
        );
    }

    #[test]
    fn marker_can_span_the_name_description_joint() {
        assert_eq!(
            reason("Wi-Fi", "Direct", 71, 1, None),
            "Virtual/filter interface (heuristic)"
        );
        assert_eq!(reason("Wi-Fi", "Dire", 71, 1, None), "");
        assert_eq!(
            reason("QoS Packet", "Scheduler", 6, 1, None),
            "Virtual/filter interface (heuristic)"
        );
        assert_eq!(
            reason("kernel", "debug", 6, 1, None),
            "Virtual/filter interface (heuristic)"
        );
    }

    #[test]
    fn overrides_win_over_heuristics() {
        assert_eq!(reason("vEthernet", "Hyper-V", 24, 1, Some(true)), "");
        assert_eq!(
            reason("Ethernet", "Intel", 6, 1, Some(false)),
            "Excluded by user"
        );
    }

    fn row<'a>(name: &'a [u16], desc: &'a [u16], typ: u32, status: i32, guid: [u8; 16]) -> Row<'a> {
        Row {
            luid: 0,
            guid,
            name,
            desc,
            typ,
            status,
            in_octets: 0,
        }
    }

    #[test]
    fn parse_guid_round_trips_with_guid_string() {
        let text = "{12345678-9ABC-DEF0-0123-456789ABCDEF}";
        let g = parse_guid(text).unwrap();
        assert_eq!(g[..4], [0x78, 0x56, 0x34, 0x12]);
        assert_eq!(guid_string(&g), text);
        assert_eq!(parse_guid(&text.to_lowercase()), Some(g));
        assert_eq!(parse_guid(&text[1..37]), Some(g));
        for bad in [
            "",
            "{}",
            "{12345678-9ABC-DEF0-0123-456789ABCDEG}",
            "{123456789ABCDEF001234567-89ABCDEF}",
            "{-2345678-9ABC-DEF0-0123-456789ABCDEF}",
        ] {
            assert_eq!(parse_guid(bad), None, "{bad}");
        }
    }

    #[test]
    fn override_keys_match_exactly_like_the_dotnet_app() {
        let g = [0xABu8; 16];
        let canonical = guid_string(&g);
        let mut map = std::collections::BTreeMap::new();
        map.insert(canonical.to_lowercase(), false);
        map.insert(canonical[1..37].to_string(), false);
        assert_eq!(Overrides::from_settings(&map).get(&g), None);
        map.insert(canonical, true);
        assert_eq!(Overrides::from_settings(&map).get(&g), Some(true));
    }

    #[test]
    fn decisions_follow_overrides() {
        let (a, b, c) = ([1u8; 16], [2u8; 16], [3u8; 16]);
        let mut map = std::collections::BTreeMap::new();
        map.insert(guid_string(&a), true);
        map.insert(guid_string(&b), false);
        map.insert("not-a-guid".to_string(), true);
        let o = Overrides::from_settings(&map);
        let (n, d) = (w("Ethernet"), w("Intel NIC"));
        let vn = w("vEthernet");
        let vd = w("Hyper-V Virtual Ethernet Adapter");

        let auto = decide(&row(&n, &d, 6, 1, c), &o);
        assert_eq!(
            (auto.included, auto.reason, auto.mode),
            (true, "", Mode::Automatic)
        );
        let auto_virtual = decide(&row(&vn, &vd, 6, 1, c), &o);
        assert_eq!(
            (auto_virtual.included, auto_virtual.reason),
            (false, "Virtual/filter interface (heuristic)")
        );
        let inc = decide(&row(&vn, &vd, 24, 1, a), &o);
        assert_eq!(
            (inc.included, inc.reason, inc.mode),
            (true, "", Mode::Include)
        );
        let exc = decide(&row(&n, &d, 6, 1, b), &o);
        assert_eq!(
            (exc.included, exc.reason, exc.mode),
            (false, "Excluded by user", Mode::Exclude)
        );
        let down = decide(&row(&n, &d, 6, 2, a), &o);
        assert_eq!(
            (down.included, down.reason, down.mode),
            (false, "Status is not Up", Mode::Include)
        );
        assert_eq!(Mode::Automatic.as_str(), "Automatic");
        assert_eq!(Mode::Include.as_str(), "Include");
        assert_eq!(Mode::Exclude.as_str(), "Exclude");
    }
    #[test]
    fn guid_string_matches_net_format() {
        let g = [
            0x78, 0x56, 0x34, 0x12, 0xBC, 0x9A, 0xF0, 0xDE, 0x01, 0x23, 0x45, 0x67, 0x89, 0xAB,
            0xCD, 0xEF,
        ];
        assert_eq!(guid_string(&g), "{12345678-9ABC-DEF0-0123-456789ABCDEF}");
    }

    #[test]
    fn every_virtual_marker_excludes_an_ethernet_adapter() {
        // Spelled out here, not taken from MARKERS: a mistyped or dropped marker must fail.
        for desc in [
            "Acme Virtual NIC",
            "WAN Miniport (IP)",
            "Acme WFP Layer",
            "Acme LightWeight Filter",
            "QoS Packet Scheduler",
            "Microsoft Network Monitor",
            "Wi-Fi Direct Adapter",
            "Software Loopback Interface",
            "Bluetooth Device (Personal Area Network)",
            "Microsoft Kernel Debug Network Adapter",
            "VMware Network Adapter VMnet8",
            "VirtualBox Host-Only Ethernet Adapter",
            "Hyper-V Ethernet Adapter",
            "TAP-Windows Adapter V9",
            "WireGuard Tunnel",
        ] {
            assert_eq!(
                reason("Ethernet", desc, 6, 1, None),
                "Virtual/filter interface (heuristic)",
                "{desc}"
            );
        }
    }

    // The table is filled through the system structures, so the walker is checked against the layout
    // the compiler derives, not against its own offsets.
    #[test]
    fn the_table_walker_reads_each_field_of_a_row() {
        let size = ROWS + 2 * size_of::<MIB_IF_ROW2>();
        let mut buf = vec![0u64; size.div_ceil(8)];
        let base = buf.as_mut_ptr() as *mut u8;
        let (alias, description) = (w("Ethernet 7"), w("Contoso Gigabit"));
        unsafe {
            (base as *mut u32).write(2);
            let rows = base.add(ROWS) as *mut MIB_IF_ROW2;
            let r = &mut *rows;
            r.InterfaceLuid.Value = 0x0006_0080_0100_0000;
            r.InterfaceIndex = 17;
            r.InterfaceGuid.data1 = 0x12345678;
            r.InterfaceGuid.data2 = 0x9ABC;
            r.InterfaceGuid.data3 = 0xDEF0;
            r.InterfaceGuid.data4 = [0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF];
            r.Alias[..alias.len()].copy_from_slice(&alias);
            r.Description[..description.len()].copy_from_slice(&description);
            r.Mtu = 1500;
            r.Type = 71;
            r.TunnelType = 3;
            r.OperStatus = 5;
            r.AdminStatus = 2;
            r.MediaConnectState = 1;
            r.ReceiveLinkSpeed = 999;
            r.InOctets = 0x1122_3344_5566_7788;
            r.InUcastPkts = 42;
            r.OutOctets = 43;
            let second = &mut *rows.add(1);
            // No terminator anywhere: the strings must stop at their bound.
            second.Alias.fill(b'a' as u16);
            second.Description.fill(b'd' as u16);
            second.InOctets = 7;
        }
        let mut seen = Vec::new();
        unsafe {
            walk_table(base, &mut |r| {
                seen.push((
                    r.luid,
                    guid_string(&r.guid),
                    String::from_utf16_lossy(r.name),
                    String::from_utf16_lossy(r.desc),
                    (r.typ, r.status, r.in_octets),
                ));
            });
        }
        assert_eq!(seen.len(), 2);
        assert_eq!(
            seen[0],
            (
                0x0006_0080_0100_0000,
                "{12345678-9ABC-DEF0-0123-456789ABCDEF}".to_string(),
                "Ethernet 7".to_string(),
                "Contoso Gigabit".to_string(),
                (71, 5, 0x1122_3344_5566_7788)
            )
        );
        assert_eq!(seen[1].2, "a".repeat(256));
        assert_eq!(seen[1].3, "d".repeat(256));
        assert_eq!(seen[1].4, (0, 0, 7));
    }

    #[test]
    fn a_polled_adapter_is_the_one_the_table_listed() {
        let mut native = SystemNative::new();
        let mut rows = Vec::new();
        assert!(native.full(|r| rows.push((r.luid, r.guid, r.typ))));
        // The software loopback is always there.
        assert!(rows.iter().any(|r| r.2 == 24));
        for (luid, guid, typ) in rows {
            // An adapter may vanish between the two calls, but never the loopback.
            match native.entry(luid) {
                Some(e) => assert_eq!(e.guid, guid),
                None => assert_ne!(typ, 24),
            }
        }
        assert!(native.entry(u64::MAX).is_none());
    }

    #[test]
    fn interface_changes_bump_the_generation_and_the_watch_can_be_cancelled() {
        let native = SystemNative::new();
        let before = native.generation();
        unsafe { on_interface_change(null(), null(), 0) };
        assert_ne!(native.generation(), before);
        watch_changes();
        assert!(!NOTIFY_HANDLE.load(Ordering::Acquire).is_null());
        unwatch_changes();
        assert!(NOTIFY_HANDLE.load(Ordering::Acquire).is_null());
        unwatch_changes();
    }
}
