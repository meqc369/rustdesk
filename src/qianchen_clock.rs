//! Qianchen Desk: keep controlled Windows PCs on the right time and, when a VPN is on, on the
//! time zone and region of the VPN exit. Checked every hour from the heartbeat (every 5
//! minutes while no VPN is detected); nothing below is changed until a VPN is on:
//! - clock: compared with the server's clock and set directly when it is off by more than
//!   2 s (NTP can be blocked or hijacked by a VPN TUN adapter); Windows time sync is also
//!   switched on, against Chinese NTP servers, every hour instead of the default 7 days;
//! - VPN exit: asked through the local proxy ports of FlClash / Clash (7890, 7897) and
//!   v2rayN (10809, 10808), or directly (TUN mode). An exit outside mainland China sets the
//!   Windows time zone (and turns off "set time zone automatically", which would put the
//!   real location back) and the region of the signed-in users.
use hbb_common::log;
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream, ToSocketAddrs},
    os::windows::process::CommandExt,
    process::Command,
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use winreg::{enums::*, RegKey};

const CHECK_INTERVAL: Duration = Duration::from_secs(3600);
/// No VPN yet (still connecting after boot, or turned off): look again soon.
const RETRY_NO_VPN: Duration = Duration::from_secs(300);
const MAX_SKEW_MS: i64 = 2000;
const NTP_SERVERS: &str = "ntp.aliyun.com,0x9 ntp.tencent.com,0x9 time.windows.com,0x9";
const PROXY_PORTS: [u16; 5] = [7890, 7897, 10809, 10808, 1080];
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

lazy_static::lazy_static! {
    static ref NEXT: Mutex<Option<Instant>> = Mutex::new(None);
    static ref REPORT: Mutex<Value> = Mutex::new(Value::Null);
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// An hourly check is due: the heartbeat asks the server for its clock (`qc_tq`).
pub fn due() -> bool {
    NEXT.lock()
        .unwrap()
        .map(|t| Instant::now() >= t)
        .unwrap_or(true)
}

/// Last result, sent with every heartbeat so the device panel can show it.
pub fn report() -> Value {
    REPORT.lock().unwrap().clone()
}

/// Run the check in the background. `skew_ms` is server clock minus ours, if measured.
/// Nothing is changed unless a VPN is on (exit outside mainland China): before the VPN has
/// connected the PC's own location and clock are left alone, and the check is repeated
/// every 5 minutes until the VPN shows up.
pub fn run(skew_ms: Option<i64>) {
    *NEXT.lock().unwrap() = Some(Instant::now() + CHECK_INTERVAL);
    std::thread::spawn(move || {
        let mut fixed = Vec::new();
        let exit = exit_info();
        let vpn = matches!(&exit, Some((_, cc, _)) if cc != "CN");
        if !vpn {
            *NEXT.lock().unwrap() = Some(Instant::now() + RETRY_NO_VPN);
        }
        if let (true, Some(s)) = (vpn, skew_ms) {
            if s.abs() > MAX_SKEW_MS {
                match set_clock(s) {
                    Ok(()) => fixed.push("time"),
                    Err(e) => log::warn!("Qianchen Desk: setting the clock failed: {e}"),
                }
            }
        }
        if vpn && ensure_ntp() {
            fixed.push("ntp");
        }
        if let Some((_, cc, iana)) = &exit {
            if vpn {
                if let Some(win) = windows_tz(iana) {
                    if current_tz().as_deref() != Some(win) {
                        if set_tz(win) {
                            fixed.push("tz");
                        }
                    }
                    disable_auto_tz();
                }
                if set_region(cc) {
                    fixed.push("region");
                }
            }
        }
        if !fixed.is_empty() {
            log::info!("Qianchen Desk: clock check fixed {fixed:?} (skew {skew_ms:?} ms, exit {exit:?})");
        }
        let (ip, cc, iana) = exit.unwrap_or_default();
        *REPORT.lock().unwrap() = json!({
            "t": now_ms() / 1000,
            "skew": skew_ms,
            "fixed": fixed,
            "vpn": vpn,
            "tz": current_tz().unwrap_or_default(),
            "exit_ip": ip,
            "exit_cc": cc,
            "exit_tz": iana,
        });
    });
}

fn run_cmd(prog: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(prog)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

// ---- clock ----

fn set_clock(skew_ms: i64) -> Result<(), String> {
    use windows::{
        core::w,
        Win32::{
            Foundation::{CloseHandle, FILETIME, HANDLE, LUID},
            Security::{
                AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES,
                SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
            },
            System::{
                SystemInformation::SetSystemTime,
                Threading::{GetCurrentProcess, OpenProcessToken},
                Time::FileTimeToSystemTime,
            },
        },
    };
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token)
            .map_err(|e| e.to_string())?;
        let mut luid = LUID::default();
        let ok = LookupPrivilegeValueW(None, w!("SeSystemtimePrivilege"), &mut luid);
        if ok.is_ok() {
            let tp = TOKEN_PRIVILEGES {
                PrivilegeCount: 1,
                Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }],
            };
            let _ = AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None);
        }
        let _ = CloseHandle(token);
        // Unix ms -> FILETIME (100 ns since 1601) -> SYSTEMTIME (UTC)
        let ft100 = ((now_ms() + skew_ms) as u64) * 10_000 + 116_444_736_000_000_000;
        let ft = FILETIME { dwLowDateTime: ft100 as u32, dwHighDateTime: (ft100 >> 32) as u32 };
        let mut st = Default::default();
        FileTimeToSystemTime(&ft, &mut st).map_err(|e| e.to_string())?;
        SetSystemTime(&st).map_err(|e| e.to_string())
    }
}

/// Windows time sync on, against reachable servers, every hour. True if anything changed.
fn ensure_ntp() -> bool {
    let lm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let base = r"SYSTEM\CurrentControlSet\Services\W32Time";
    let (Ok(svc), Ok(params), Ok(client)) = (
        lm.open_subkey_with_flags(base, KEY_READ | KEY_WRITE),
        lm.open_subkey_with_flags(format!(r"{base}\Parameters"), KEY_READ | KEY_WRITE),
        lm.open_subkey_with_flags(format!(r"{base}\TimeProviders\NtpClient"), KEY_READ | KEY_WRITE),
    ) else {
        return false;
    };
    let mut changed = false;
    if svc.get_value::<u32, _>("Start").ok() != Some(2) {
        changed |= svc.set_value("Start", &2u32).is_ok();
    }
    if params.get_value::<String, _>("NtpServer").ok().as_deref() != Some(NTP_SERVERS) {
        changed |= params.set_value("NtpServer", &NTP_SERVERS).is_ok();
    }
    if params.get_value::<String, _>("Type").ok().as_deref() != Some("NTP") {
        changed |= params.set_value("Type", &"NTP").is_ok();
    }
    if client.get_value::<u32, _>("SpecialPollInterval").ok() != Some(3600) {
        changed |= client.set_value("SpecialPollInterval", &3600u32).is_ok();
    }
    if changed {
        let _ = run_cmd("net", &["start", "w32time"]);
        let _ = run_cmd("w32tm", &["/config", "/update"]);
        let _ = run_cmd("w32tm", &["/resync", "/nowait"]);
    }
    changed
}

// ---- VPN exit ----

/// (exit IP, country code, IANA time zone) of traffic leaving through the VPN.
fn exit_info() -> Option<(String, String, String)> {
    let local = |p: u16| SocketAddr::from(([127, 0, 0, 1], p));
    for port in PROXY_PORTS {
        if TcpStream::connect_timeout(&local(port), Duration::from_millis(500)).is_err() {
            continue;
        }
        if let Some(r) = lookup(Some(local(port))) {
            return Some(r);
        }
    }
    lookup(None) // TUN mode, or no VPN
}

/// Ask an IP lookup service over plain HTTP, through `proxy` (an HTTP / mixed port) if given.
fn lookup(proxy: Option<SocketAddr>) -> Option<(String, String, String)> {
    for (host, path) in [
        ("ip-api.com", "/json/?fields=status,countryCode,timezone,query"),
        ("ipwho.is", "/"),
    ] {
        let Some(body) = http_get(proxy, host, path) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&body) else { continue };
        let s = |x: &Value| x.as_str().unwrap_or_default().to_owned();
        let r = if host == "ip-api.com" {
            (s(&v["query"]), s(&v["countryCode"]), s(&v["timezone"]))
        } else {
            (s(&v["ip"]), s(&v["country_code"]), s(&v["timezone"]["id"]))
        };
        if !r.0.is_empty() && r.1.len() == 2 && !r.2.is_empty() {
            return Some(r);
        }
    }
    None
}

fn http_get(proxy: Option<SocketAddr>, host: &str, path: &str) -> Option<String> {
    let addr = match proxy {
        Some(a) => a,
        None => (host, 80).to_socket_addrs().ok()?.next()?,
    };
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
    s.set_write_timeout(Some(Duration::from_secs(5))).ok()?;
    let target = if proxy.is_some() { format!("http://{host}{path}") } else { path.to_owned() };
    write!(s, "GET {target} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: curl/8\r\nAccept: application/json\r\nConnection: close\r\n\r\n").ok()?;
    let mut buf = Vec::new();
    let _ = s.take(256 * 1024).read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf);
    if !text.starts_with("HTTP/1.") || !text.split(' ').nth(1).map(|c| c == "200").unwrap_or(false) {
        return None;
    }
    // The JSON object, whatever the transfer encoding around it.
    let body = &text[text.find("\r\n\r\n")?..];
    Some(body[body.find('{')?..=body.rfind('}')?].to_owned())
}

// ---- time zone and region ----

fn windows_tz(iana: &str) -> Option<&'static str> {
    let t = crate::qianchen_clock_tz::IANA_TO_WINDOWS;
    t.binary_search_by(|(k, _)| (*k).cmp(iana)).ok().map(|i| t[i].1)
}

fn current_tz() -> Option<String> {
    run_cmd("tzutil", &["/g"]).map(|s| s.trim_end_matches("_dstoff").to_owned())
}

fn set_tz(win: &str) -> bool {
    run_cmd("tzutil", &["/s", win]).is_some()
}

/// "Set time zone automatically" would move the zone back to where the PC really is.
fn disable_auto_tz() {
    if let Ok(k) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(
        r"SYSTEM\CurrentControlSet\Services\tzautoupdate",
        KEY_READ | KEY_WRITE,
    ) {
        if k.get_value::<u32, _>("Start").ok() != Some(4) {
            let _ = k.set_value("Start", &4u32);
        }
    }
}

lazy_static::lazy_static! {
    static ref GEO_IDS: Mutex<Vec<i32>> = Mutex::new(Vec::new());
}

unsafe extern "system" fn collect_geo(id: i32) -> windows::core::BOOL {
    GEO_IDS.lock().unwrap().push(id);
    true.into()
}

/// Windows GeoID of a two-letter country code.
fn geo_id(cc: &str) -> Option<i32> {
    use windows::Win32::Globalization::{EnumSystemGeoID, GetGeoInfoW, GEOCLASS_NATION, GEO_ISO2};
    let ids = {
        let mut g = GEO_IDS.lock().unwrap();
        if g.is_empty() {
            drop(g);
            unsafe {
                let _ = EnumSystemGeoID(GEOCLASS_NATION.0 as u32, 0, Some(collect_geo));
            }
            g = GEO_IDS.lock().unwrap();
        }
        g.clone()
    };
    ids.into_iter().find(|&id| {
        let mut buf = [0u16; 8];
        let n = unsafe { GetGeoInfoW(id, GEO_ISO2, Some(&mut buf), 0) };
        n > 1 && String::from_utf16_lossy(&buf[..n as usize - 1]).eq_ignore_ascii_case(cc)
    })
}

/// Region ("country or region" in Settings) of every signed-in user. True if any changed.
fn set_region(cc: &str) -> bool {
    let Some(id) = geo_id(cc) else { return false };
    let users = RegKey::predef(HKEY_USERS);
    let mut changed = false;
    for sid in users.enum_keys().flatten() {
        if !sid.starts_with("S-1-5-21-") || sid.ends_with("_Classes") {
            continue;
        }
        let Ok((k, _)) = users.create_subkey(format!(r"{sid}\Control Panel\International\Geo")) else {
            continue;
        };
        if k.get_value::<String, _>("Nation").ok() != Some(id.to_string()) {
            changed |= k.set_value("Nation", &id.to_string()).is_ok();
            let _ = k.set_value("Name", &cc.to_uppercase());
        }
    }
    changed
}
