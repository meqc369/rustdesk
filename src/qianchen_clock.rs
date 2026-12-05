//! Qianchen Desk: put controlled Windows PCs on the time zone, region and time of their
//! VPN exit. Looked at from the heartbeat every hour (every 5 minutes while no VPN is seen):
//! - nothing is changed unless a VPN is on (exit outside mainland China); right after boot
//!   the VPN may not be connected yet;
//! - the first time a VPN is seen: Windows time zone (and "set time zone automatically" off,
//!   it would put the real location back), region of the signed-in users, Windows time sync
//!   (Chinese NTP servers, once a day). Remembered in the `qc-clock-tz-set` option (only once the zone really changed) and not
//!   changed again, unless the controller asks for it (`apply_now`, the panel's button);
//! - the clock: compared with the server's and set directly when off by more than 2 s, at
//!   most once a day;
//! - VPN exit: asked through the signed-in users' system proxy (any client: FlClash, v2rayN,
//!   RocketPort...), then the usual local ports, then directly (TUN mode).
use hbb_common::{config::Config, log};
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream, ToSocketAddrs},
    os::windows::process::CommandExt,
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use winreg::{enums::*, RegKey};

const CHECK_INTERVAL: Duration = Duration::from_secs(3600);
/// No VPN yet (still connecting after boot, or turned off): look again soon.
const RETRY_NO_VPN: Duration = Duration::from_secs(300);
const TIME_FIX_INTERVAL: Duration = Duration::from_secs(86400);
// New key: builds 45-47 marked PCs as done even when the zone change had failed, so every
// PC sets it once more with the fixed method.
const APPLIED: &str = "qc-clock-tz-set";
const MAX_SKEW_MS: i64 = 2000;
const NTP_POLL_SECS: u32 = 86400;
const NTP_SERVERS: &str = "ntp.aliyun.com,0x9 ntp.tencent.com,0x9 time.windows.com,0x9";
const PROXY_PORTS: [u16; 7] = [7890, 7897, 10809, 10808, 2080, 7891, 1080];
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

lazy_static::lazy_static! {
    static ref NEXT: Mutex<Option<Instant>> = Mutex::new(None);
    static ref LAST_TIME_FIX: Mutex<Option<Instant>> = Mutex::new(None);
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

static FORCE: AtomicBool = AtomicBool::new(false);

/// The controller asked to set time zone, region and time from the current VPN exit again.
/// Runs with the next heartbeat (it brings the server's clock).
pub fn apply_now() {
    FORCE.store(true, Ordering::SeqCst);
    *NEXT.lock().unwrap() = None;
}

/// Last result, sent with every heartbeat so the device panel can show it.
pub fn report() -> Value {
    REPORT.lock().unwrap().clone()
}

/// Run the check in the background. `skew_ms` is server clock minus ours, if measured.
/// One check; `skew_ms` is server clock minus ours, if measured.
pub fn run(skew_ms: Option<i64>) {
    *NEXT.lock().unwrap() = Some(Instant::now() + CHECK_INTERVAL);
    let force = FORCE.swap(false, Ordering::SeqCst);
    std::thread::spawn(move || {
        let mut fixed = Vec::new();
        let mut tz_err = String::new();
        let exit = exit_info();
        let vpn = matches!(&exit, Some((_, cc, _)) if cc != "CN");
        if !vpn {
            *NEXT.lock().unwrap() = Some(Instant::now() + RETRY_NO_VPN);
        }
        if let (true, Some((_, cc, iana))) = (vpn, &exit) {
            if force || Config::get_option(APPLIED).is_empty() {
                let mut tz_ok = true;
                if let Some(win) = windows_tz(iana) {
                    disable_auto_tz();
                    if current_tz().as_deref() != Some(win) {
                        match set_tz(win) {
                            Ok(()) => fixed.push("tz"),
                            Err(e) => {
                                log::warn!("Qianchen Desk: setting the time zone to {win} failed: {e}");
                                tz_err = e;
                                tz_ok = false;
                            }
                        }
                    }
                }
                if set_region(cc) {
                    fixed.push("region");
                }
                if ensure_ntp() {
                    fixed.push("ntp");
                }
                // Retried next hour if the zone could not be set.
                if tz_ok {
                    Config::set_option(APPLIED.to_owned(), format!("{cc} {iana}"));
                }
            }
            let time_due = force
                || LAST_TIME_FIX.lock().unwrap().map(|t| t.elapsed() >= TIME_FIX_INTERVAL).unwrap_or(true);
            if let (true, Some(s)) = (time_due, skew_ms) {
                if s.abs() > MAX_SKEW_MS {
                    match set_clock(s) {
                        Ok(()) => fixed.push("time"),
                        Err(e) => {
                            // Same missing privilege: let Windows time sync fix it as SYSTEM.
                            log::warn!("Qianchen Desk: setting the clock failed: {e}, resyncing as SYSTEM");
                            let _ = run_as_system_task("w32tm /resync /force", || false);
                        }
                    }
                }
                *LAST_TIME_FIX.lock().unwrap() = Some(Instant::now());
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
            "forced": force,
            "applied": Config::get_option(APPLIED),
            "tz_err": tz_err,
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

/// Enable a privilege the SYSTEM token holds but has switched off by default.
fn enable_privilege(name: windows::core::PCWSTR) {
    use windows::Win32::{
        Foundation::{CloseHandle, HANDLE, LUID},
        Security::{
            AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
            TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
        },
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token).is_err() {
            return;
        }
        let mut luid = LUID::default();
        if LookupPrivilegeValueW(None, name, &mut luid).is_ok() {
            let tp = TOKEN_PRIVILEGES {
                PrivilegeCount: 1,
                Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }],
            };
            let _ = AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None);
        }
        let _ = CloseHandle(token);
    }
}

fn set_clock(skew_ms: i64) -> Result<(), String> {
    use windows::{
        core::w,
        Win32::{
            Foundation::FILETIME,
            System::{SystemInformation::SetSystemTime, Time::FileTimeToSystemTime},
        },
    };
    enable_privilege(w!("SeSystemtimePrivilege"));
    unsafe {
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
    if client.get_value::<u32, _>("SpecialPollInterval").ok() != Some(NTP_POLL_SECS) {
        changed |= client.set_value("SpecialPollInterval", &NTP_POLL_SECS).is_ok();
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
    for addr in system_proxies() {
        if let Some(r) = lookup(Some(addr)) {
            return Some(r);
        }
    }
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

/// HTTP proxies set as "system proxy" by the signed-in users (we run as SYSTEM, which has
/// none of its own). "host:port", or "http=host:port;https=...;socks=..." per scheme.
fn system_proxies() -> Vec<SocketAddr> {
    let users = RegKey::predef(HKEY_USERS);
    let mut out = Vec::new();
    for sid in users.enum_keys().flatten() {
        if !sid.starts_with("S-1-5-21-") || sid.ends_with("_Classes") {
            continue;
        }
        let Ok(k) = users.open_subkey(format!(r"{sid}\Software\Microsoft\Windows\CurrentVersion\Internet Settings")) else {
            continue;
        };
        if k.get_value::<u32, _>("ProxyEnable").ok() != Some(1) {
            continue;
        }
        let server: String = k.get_value("ProxyServer").unwrap_or_default();
        let entry = if server.contains('=') {
            server
                .split(';')
                .find_map(|e| e.strip_prefix("http=").or_else(|| e.strip_prefix("https=")))
                .unwrap_or_default()
                .to_owned()
        } else {
            server
        };
        let entry = entry.trim().trim_start_matches("http://");
        if let Some(a) = entry.to_socket_addrs().ok().and_then(|mut a| a.next()) {
            if !out.contains(&a) {
                out.push(a);
            }
        }
    }
    out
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

/// Set the Windows time zone and check it really changed. Our process runs with a SYSTEM
/// token borrowed from the session (winlogon), which lacks SeTimeZonePrivilege on many PCs
/// (0x80070522, tzutil exits 5). So: the API first, then tzutil, then tzutil run once by
/// Task Scheduler as SYSTEM, whose token has the privilege.
fn set_tz(win: &str) -> Result<(), String> {
    let api = set_tz_api(win);
    if current_tz().as_deref() == Some(win) {
        return Ok(());
    }
    let direct = run_code("tzutil", &["/s", win]);
    if current_tz().as_deref() == Some(win) {
        return Ok(());
    }
    let task = run_as_system_task(&format!("tzutil /s \"{win}\""), || {
        current_tz().as_deref() == Some(win)
    });
    if task.is_ok() {
        return Ok(());
    }
    Err(format!(
        "api: {}; tzutil {}; task: {}",
        api.err().unwrap_or_default(),
        direct,
        task.err().unwrap_or_default()
    )
    .chars()
    .take(200)
    .collect())
}

/// Exit code of a command (-1 if it could not start); its text output is in the local code
/// page, so it is not shown.
fn run_code(prog: &str, args: &[&str]) -> i32 {
    Command::new(prog)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()
        .and_then(|o| o.status.code())
        .unwrap_or(-1)
}

/// Run `cmdline` once as SYSTEM through Task Scheduler and wait up to 15 s for `done`.
fn run_as_system_task(cmdline: &str, done: impl Fn() -> bool) -> Result<(), String> {
    const TASK: &str = "QianchenDeskClock";
    let schtasks = |args: String| -> i32 {
        Command::new("schtasks")
            .raw_arg(args)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()
            .and_then(|o| o.status.code())
            .unwrap_or(-1)
    };
    // Inside /tr the command's own quotes are written as \".
    let tr = cmdline.replace('"', "\\\"");
    let created = schtasks(format!(
        "/create /f /ru SYSTEM /rl HIGHEST /sc once /st 00:00 /tn {TASK} /tr \"{tr}\""
    ));
    if created != 0 {
        return Err(format!("create {created}"));
    }
    let ran = schtasks(format!("/run /tn {TASK}"));
    let mut ok = false;
    if ran == 0 {
        for _ in 0..30 {
            std::thread::sleep(Duration::from_millis(500));
            if done() {
                ok = true;
                break;
            }
        }
    }
    schtasks(format!("/delete /f /tn {TASK}"));
    if ok {
        Ok(())
    } else {
        Err(format!("run {ran}, not applied"))
    }
}

fn set_tz_api(win: &str) -> Result<(), String> {
    use windows::{
        core::w,
        Win32::{Foundation::SYSTEMTIME, System::Time::*},
    };
    let key = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(format!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Time Zones\{win}"))
        .map_err(|e| format!("no zone {win}: {e}"))?;
    let tzi = key.get_raw_value("TZI").map_err(|e| e.to_string())?.bytes;
    if tzi.len() < 44 {
        return Err("bad TZI".to_owned());
    }
    let i32_at = |o: usize| i32::from_le_bytes([tzi[o], tzi[o + 1], tzi[o + 2], tzi[o + 3]]);
    let st_at = |o: usize| {
        let w = |k: usize| u16::from_le_bytes([tzi[o + 2 * k], tzi[o + 2 * k + 1]]);
        SYSTEMTIME { wYear: w(0), wMonth: w(1), wDayOfWeek: w(2), wDay: w(3), wHour: w(4), wMinute: w(5), wSecond: w(6), wMilliseconds: w(7) }
    };
    fn copy<const N: usize>(dst: &mut [u16; N], s: &str) {
        for (d, c) in dst.iter_mut().take(N - 1).zip(s.encode_utf16()) {
            *d = c;
        }
    }
    let mut dtzi = DYNAMIC_TIME_ZONE_INFORMATION {
        Bias: i32_at(0),
        StandardBias: i32_at(4),
        DaylightBias: i32_at(8),
        StandardDate: st_at(12),
        DaylightDate: st_at(28),
        ..Default::default()
    };
    copy(&mut dtzi.StandardName, &key.get_value::<String, _>("Std").unwrap_or_default());
    copy(&mut dtzi.DaylightName, &key.get_value::<String, _>("Dlt").unwrap_or_default());
    copy(&mut dtzi.TimeZoneKeyName, win);
    enable_privilege(w!("SeTimeZonePrivilege"));
    unsafe { SetDynamicTimeZoneInformation(&dtzi) }.map_err(|e| e.to_string())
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
    let _ = run_cmd("sc", &["stop", "tzautoupdate"]);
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
