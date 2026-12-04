use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

#[cfg(not(any(target_os = "ios")))]
use crate::{common::API_LOG_INTERVAL, ui_interface::get_builtin_option, Connection};
use hbb_common::{
    config::{self, Config, LocalConfig},
    log,
    tokio::{self, sync::broadcast, time::Instant},
};
use base::config::keys;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const TIME_HEARTBEAT: Duration = Duration::from_secs(15);
const UPLOAD_SYSINFO_TIMEOUT: Duration = Duration::from_secs(120);
const TIME_CONN: Duration = Duration::from_secs(3);

#[cfg(not(any(target_os = "ios")))]
lazy_static::lazy_static! {
    static ref SENDER : Mutex<broadcast::Sender<Vec<i32>>> = Mutex::new(start_hbbs_sync());
    static ref PRO: Arc<Mutex<bool>> = Default::default();
    // Qianchen Desk: result of the last console command, sent with the next heartbeat.
    static ref QC_ACK: Mutex<Option<Value>> = Default::default();
    // Qianchen Desk: base64 JPEG thumbnail waiting for the next heartbeat.
    static ref QC_THUMB: Mutex<Option<String>> = Default::default();
    // Qianchen Desk: why the last console command was refused (reported once to the server).
    static ref QC_REJECT: Mutex<Option<String>> = Default::default();
}

#[cfg(not(any(target_os = "ios")))]
pub fn start() {
    let _sender = SENDER.lock().unwrap();
}

#[cfg(not(target_os = "ios"))]
pub fn signal_receiver() -> broadcast::Receiver<Vec<i32>> {
    SENDER.lock().unwrap().subscribe()
}

#[cfg(not(any(target_os = "ios")))]
fn start_hbbs_sync() -> broadcast::Sender<Vec<i32>> {
    let (tx, _rx) = broadcast::channel::<Vec<i32>>(16);
    std::thread::spawn(move || start_hbbs_sync_async());
    return tx;
}

#[derive(Debug, Serialize, Deserialize)]
pub struct StrategyOptions {
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub config_options: HashMap<String, String>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub extra: HashMap<String, String>,
}

struct InfoUploaded {
    uploaded: bool,
    url: String,
    last_uploaded: Option<Instant>,
    id: String,
    username: Option<String>,
}

impl Default for InfoUploaded {
    fn default() -> Self {
        Self {
            uploaded: false,
            url: "".to_owned(),
            last_uploaded: None,
            id: "".to_owned(),
            username: None,
        }
    }
}

impl InfoUploaded {
    fn uploaded(url: String, id: String, username: String) -> Self {
        Self {
            uploaded: true,
            url,
            last_uploaded: None,
            id,
            username: Some(username),
        }
    }
}

#[cfg(not(any(target_os = "ios")))]
#[tokio::main(flavor = "current_thread")]
async fn start_hbbs_sync_async() {
    let mut interval = crate::rustdesk_interval(tokio::time::interval_at(
        Instant::now() + TIME_CONN,
        TIME_CONN,
    ));
    let mut last_sent: Option<Instant> = None;
    let mut info_uploaded = InfoUploaded::default();
    let mut sysinfo_ver = "".to_owned();
    loop {
        tokio::select! {
            _ = interval.tick() => {
                let url = heartbeat_url();
                let id = Config::get_id();
                if url.is_empty() {
                    *PRO.lock().unwrap() = false;
                    continue;
                }
                if config::option2bool("stop-service", &Config::get_option("stop-service")) {
                    continue;
                }
                let conns = Connection::alive_conns();
                if info_uploaded.uploaded && (url != info_uploaded.url || id != info_uploaded.id) {
                    info_uploaded.uploaded = false;
                    *PRO.lock().unwrap() = false;
                }
                // For Windows:
                // We can't skip uploading sysinfo when the username is empty, because the username may
                // always be empty before login. We also need to upload the other sysinfo info.
                //
                // https://github.com/rustdesk/rustdesk/discussions/8031
                // We still need to check the username after uploading sysinfo, because
                // 1. The username may be empty when logining in, and it can be fetched after a while.
                //    In this case, we need to upload sysinfo again.
                // 2. The username may be changed after uploading sysinfo, and we need to upload sysinfo again.
                //
                // The Windows session will switch to the last user session before the restart,
                // so it may be able to get the username before login.
                // But strangely, sometimes we can get the username before login,
                // we may not be able to get the username before login after the next restart.
                let mut v = crate::get_sysinfo();
                let sys_username = v["username"].as_str().unwrap_or_default().to_string();
                // Though the username comparison is only necessary on Windows,
                // we still keep the comparison on other platforms for consistency.
                let need_upload = (!info_uploaded.uploaded || info_uploaded.username.as_ref() != Some(&sys_username)) &&
                    info_uploaded.last_uploaded.map(|x| x.elapsed() >= UPLOAD_SYSINFO_TIMEOUT).unwrap_or(true);
                if need_upload {
                    v["version"] = json!(crate::VERSION);
                    v["id"] = json!(id);
                    v["uuid"] = json!(crate::encode64(hbb_common::get_uuid()));
                    let ab_name = Config::get_option(keys::OPTION_PRESET_ADDRESS_BOOK_NAME);
                    if !ab_name.is_empty() {
                        v[keys::OPTION_PRESET_ADDRESS_BOOK_NAME] = json!(ab_name);
                    }
                    let ab_tag = Config::get_option(keys::OPTION_PRESET_ADDRESS_BOOK_TAG);
                    if !ab_tag.is_empty() {
                        v[keys::OPTION_PRESET_ADDRESS_BOOK_TAG] = json!(ab_tag);
                    }
                    let ab_alias = Config::get_option(keys::OPTION_PRESET_ADDRESS_BOOK_ALIAS);
                    if !ab_alias.is_empty() {
                        v[keys::OPTION_PRESET_ADDRESS_BOOK_ALIAS] = json!(ab_alias);
                    }
                    let ab_password = Config::get_option(keys::OPTION_PRESET_ADDRESS_BOOK_PASSWORD);
                    if !ab_password.is_empty() {
                        v[keys::OPTION_PRESET_ADDRESS_BOOK_PASSWORD] = json!(ab_password);
                    }
                    let ab_note = Config::get_option(keys::OPTION_PRESET_ADDRESS_BOOK_NOTE);
                    if !ab_note.is_empty() {
                        v[keys::OPTION_PRESET_ADDRESS_BOOK_NOTE] = json!(ab_note);
                    }
                    let username = get_builtin_option(keys::OPTION_PRESET_USERNAME);
                    if !username.is_empty() {
                        v[keys::OPTION_PRESET_USERNAME] = json!(username);
                    }
                    let strategy_name = get_builtin_option(keys::OPTION_PRESET_STRATEGY_NAME);
                    if !strategy_name.is_empty() {
                        v[keys::OPTION_PRESET_STRATEGY_NAME] = json!(strategy_name);
                    }
                    let device_group_name = get_builtin_option(keys::OPTION_PRESET_DEVICE_GROUP_NAME);
                    if !device_group_name.is_empty() {
                        v[keys::OPTION_PRESET_DEVICE_GROUP_NAME] = json!(device_group_name);
                    }
                    let device_username = Config::get_option(keys::OPTION_PRESET_DEVICE_USERNAME);
                    if !device_username.is_empty() {
                        v["username"] = json!(device_username);
                    }
                    let device_name = Config::get_option(keys::OPTION_PRESET_DEVICE_NAME);
                    if !device_name.is_empty() {
                        v["hostname"] = json!(device_name);
                    }
                    let note = Config::get_option(keys::OPTION_PRESET_NOTE);
                    if !note.is_empty() {
                        v[keys::OPTION_PRESET_NOTE] = json!(note);
                    }
                    let v = v.to_string();
                    let mut hash = "".to_owned();
                    if crate::is_public(&url) {
                        use sha2::{Digest, Sha256};
                        let mut hasher = Sha256::new();
                        hasher.update(url.as_bytes());
                        hasher.update(&v.as_bytes());
                        let res = hasher.finalize();
                        hash = hbb_common::base64::encode(&res[..]);
                        let old_hash = config::Status::get("sysinfo_hash");
                        let ver = config::Status::get("sysinfo_ver"); // sysinfo_ver is the version of sysinfo on server's side
                        if hash == old_hash {
                            // When the api doesn't exist, Ok("") will be returned in test.
                            let samever = match crate::post_request(url.replace("heartbeat", "sysinfo_ver"), "".to_owned(), "").await {
                                Ok(x)  => {
                                    sysinfo_ver = x.clone();
                                    *PRO.lock().unwrap() = true;
                                    x == ver
                                }
                                _ => {
                                    false // to make sure Pro can be assigned in below post for old
                                            // hbbs pro not supporting sysinfo_ver, use false for ensuring
                                }
                            };
                            if samever {
                                info_uploaded = InfoUploaded::uploaded(url.clone(), id.clone(), sys_username);
                                log::info!("sysinfo not changed, skip upload");
                                continue;
                            }
                        }
                    }
                    match crate::post_request(url.replace("heartbeat", "sysinfo"), v, "").await {
                        Ok(x)  => {
                            if x == "SYSINFO_UPDATED" {
                                info_uploaded = InfoUploaded::uploaded(url.clone(), id.clone(), sys_username);
                                log::info!("sysinfo updated");
                                if !hash.is_empty() {
                                    config::Status::set("sysinfo_hash", hash);
                                    config::Status::set("sysinfo_ver", sysinfo_ver.clone());
                                }
                                *PRO.lock().unwrap() = true;
                            } else if x == "ID_NOT_FOUND" {
                                info_uploaded.last_uploaded = None; // next heartbeat will upload sysinfo again
                            } else {
                                info_uploaded.last_uploaded = Some(Instant::now());
                            }
                        }
                        _ => {
                            info_uploaded.last_uploaded = Some(Instant::now());
                        }
                    }
                }
                // Qianchen Desk: while the rendezvous server is unreachable over UDP, the heartbeat
                // is how relay requests reach us, so send it every tick (3 s).
                // Qianchen Desk: a device that reaches the ID server only over TCP is not reachable
                // through it (the open-source hbbs answers TCP registration with NOT_SUPPORT), so it
                // keeps the fast heartbeat that carries relay requests.
                let registered = config::get_online_state() > 0
                    && !crate::is_udp_disabled()
                    && !config::use_ws()
                    && !Config::is_proxy();
                let thumb_ready = QC_THUMB.lock().unwrap().is_some();
                if registered && conns.is_empty() && QC_ACK.lock().unwrap().is_none() && !thumb_ready && last_sent.map(|x| x.elapsed() < TIME_HEARTBEAT).unwrap_or(false) {
                    continue;
                }
                last_sent = Some(Instant::now());
                let mut v = Value::default();
                v["id"] = json!(id);
                v["uuid"] = json!(crate::encode64(hbb_common::get_uuid()));
                v["ver"] = json!(hbb_common::get_version_number(crate::VERSION));
                if !conns.is_empty() {
                    v["conns"] = json!(conns);
                }
                let modified_at = LocalConfig::get_option("strategy_timestamp").parse::<i64>().unwrap_or(0);
                v["modified_at"] = json!(modified_at);
                if let Some(ack) = QC_ACK.lock().unwrap().take() {
                    v["qc_ack"] = ack;
                }
                // Qianchen Desk: LAN addresses, shown to controllers on the same network.
                #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
                {
                    v["qc_lan"] = json!(crate::lan::local_lan_ipv4s().join(","));
                    v["qc_pk"] = json!(crate::encode64(Config::get_key_pair().1));
                    v["qc_stats"] = crate::qianchen_stats::snapshot();
                    v["qc_mac"] = json!(crate::lan::local_macs().join(","));
                    v["qc_t"] = json!(std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0));
                    if let Some(r) = QC_REJECT.lock().unwrap().take() {
                        v["qc_rej"] = json!(r);
                    }
                    if let Some(jpg) = QC_THUMB.lock().unwrap().take() {
                        v["qc_thumb"] = json!(jpg);
                    }
                }
                // Qianchen Desk: hourly clock / time zone check (installed Windows PCs).
                #[cfg(windows)]
                let clock_t0 = if crate::platform::is_installed() {
                    let r = crate::qianchen_clock::report();
                    if !r.is_null() {
                        v["qc_clock"] = r;
                    }
                    crate::qianchen_clock::due().then(|| {
                        v["qc_tq"] = json!(1);
                        crate::qianchen_clock::now_ms()
                    })
                } else {
                    None
                };
                let response = crate::post_request(url.clone(), v.to_string(), "").await;
                #[cfg(windows)]
                if let (Some(t0), Ok(body)) = (clock_t0, &response) {
                    let t1 = crate::qianchen_clock::now_ms();
                    let server_ms = serde_json::from_str::<Value>(body).ok()
                        .and_then(|r| r["qc_ms"].as_i64());
                    // Server clock minus ours, taken at the middle of the round trip.
                    let skew = server_ms.filter(|_| t1 - t0 < 5_000).map(|ms| ms - (t0 + t1) / 2);
                    crate::qianchen_clock::run(skew);
                }
                if let Err(err) = &response {
                    hbb_common::throttled_log!(API_LOG_INTERVAL, warn, "Heartbeat failed: {err:?}");
                }
                if let Ok(s) = response {
                    if let Ok(mut rsp) = serde_json::from_str::<HashMap::<&str, Value>>(&s) {
                        if rsp.remove("sysinfo").is_some() {
                            info_uploaded.uploaded = false;
                            config::Status::set("sysinfo_hash", "".to_owned());
                            log::info!("sysinfo required to forcely update");
                        }
                        // Qianchen Desk: someone is looking at the thumbnail view.
                        #[cfg(any(target_os = "windows", target_os = "macos"))]
                        if rsp.remove("qc_thumb").is_some() && conns.is_empty() {
                            std::thread::spawn(|| match crate::qianchen_thumb::capture_jpeg() {
                                Ok(jpg) => *QC_THUMB.lock().unwrap() = Some(crate::encode64(jpg)),
                                Err(e) => {
                                    log::debug!("thumbnail: {e}");
                                    // Shown in the server's device diagnostics (agent log).
                                    *QC_REJECT.lock().unwrap() = Some(format!("thumbnail: {e}"));
                                }
                            });
                        }
                        if let Some(cmd) = rsp.remove("qc_cmd") {
                            // The server's clock, so a device with a wrong clock still takes commands.
                            let server_now = rsp.get("qc_now").and_then(|v| v.as_i64());
                            if let Some(cmd) = cmd.as_str() {
                                handle_qc_cmd(&id, cmd, server_now).await;
                            }
                        }
                        if let Some(conns)  = rsp.remove("disconnect") {
                                if let Ok(conns) = serde_json::from_value::<Vec<i32>>(conns) {
                                    SENDER.lock().unwrap().send(conns).ok();
                                }
                        }
                        if let Some(strategy) = rsp.remove("strategy") {
                            if let Ok(strategy) = serde_json::from_value::<StrategyOptions>(strategy) {
                                if let Err(error) = handle_config_options(strategy.config_options).await {
                                    hbb_common::throttled_log!(API_LOG_INTERVAL, error, "Strategy update rejected: {error}");
                                    continue;
                                }
                                log::info!("strategy updated");
                            }
                        }
                        if let Some(rsp_modified_at) = rsp.remove("modified_at") {
                            if let Ok(rsp_modified_at) = serde_json::from_value::<i64>(rsp_modified_at) {
                                if rsp_modified_at != modified_at {
                                    LocalConfig::set_option("strategy_timestamp".to_string(), rsp_modified_at.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Qianchen Desk: run a command from the web console. The server signs it with the
/// rendezvous key the client already trusts; replays and stale commands are refused.
#[cfg(not(any(target_os = "ios")))]
async fn handle_qc_cmd(id: &str, signed: &str, server_now: Option<i64>) {
    let reject = |why: String| {
        log::warn!("Rejected console command: {why}");
        *QC_REJECT.lock().unwrap() = Some(why);
    };
    let key = crate::get_key(true).await;
    let Some(pk) = crate::common::get_rs_pk(&key) else {
        return reject(format!("bad key ({} chars)", key.len()));
    };
    let Ok(raw) = crate::decode64(signed) else { return reject("not base64".to_owned()) };
    let Ok(payload) = hbb_common::sodiumoxide::crypto::sign::verify(&raw, &pk) else {
        return reject(format!("signature, key {}", &key.chars().take(8).collect::<String>()));
    };
    let Ok(cmd) = serde_json::from_slice::<Value>(&payload) else { return reject("json".to_owned()) };
    let cid = cmd["cid"].as_i64().unwrap_or(0);
    let ts = cmd["ts"].as_i64().unwrap_or(0);
    let now = server_now.unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    });
    let last = LocalConfig::get_option("qc-last-cmd").parse::<i64>().unwrap_or(0);
    if cmd["id"].as_str() != Some(id) || cid <= last || (now - ts).abs() > 600 {
        return reject(format!(
            "cid {cid} last {last} id {:?}/{id} skew {}",
            cmd["id"].as_str(),
            now - ts
        ));
    }
    LocalConfig::set_option("qc-last-cmd".to_owned(), cid.to_string());
    let action = cmd["action"].as_str().unwrap_or_default().to_owned();
    log::info!("Console command {cid}: {action}");
    let mut hash = String::new();
    let (ok, msg) = match action.as_str() {
        "password" => {
            let pw = cmd["pw"].as_str().unwrap_or_default();
            if pw.len() < 6 {
                (false, "password too short".to_owned())
            } else if Config::set_permanent_password(pw) {
                // Same digest the address book stores, so saved logins keep working.
                use sha2::{Digest, Sha256};
                let mut h = Sha256::new();
                h.update(pw);
                h.update(Config::get_salt());
                hash = crate::encode64(h.finalize());
                (true, String::new())
            } else {
                (false, "password change is disabled on this device".to_owned())
            }
        }
        #[cfg(target_os = "android")]
        "restart" | "shutdown" => (false, "not supported on Android".to_owned()),
        #[cfg(not(target_os = "android"))]
        "restart" | "shutdown" => {
            let shutdown = action == "shutdown";
            // Leave time for the acknowledgement heartbeat.
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(5));
                let res = if shutdown {
                    #[cfg(any(target_os = "linux", target_os = "windows"))]
                    let r = system_shutdown::force_shutdown();
                    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
                    let r = system_shutdown::shutdown();
                    r
                } else {
                    #[cfg(any(target_os = "linux", target_os = "windows"))]
                    let r = system_shutdown::force_reboot();
                    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
                    let r = system_shutdown::reboot();
                    r
                };
                if let Err(e) = res {
                    log::error!("Console {}: {}", if shutdown { "shutdown" } else { "restart" }, e);
                }
            });
            (true, String::new())
        }
        "relay" => {
            let uuid = cmd["uuid"].as_str().unwrap_or_default().to_owned();
            let relay = cmd["relay"].as_str().unwrap_or_default().to_owned();
            let server = crate::rendezvous_mediator::QC_SERVER.lock().unwrap().clone();
            match server {
                Some(server) if !uuid.is_empty() && !relay.is_empty() => {
                    log::info!("Qianchen Desk: relay requested over heartbeat, uuid {uuid}");
                    tokio::spawn(crate::server::create_relay_connection(
                        server,
                        relay,
                        uuid,
                        "0.0.0.0:0".parse().unwrap(),
                        true,
                        true,
                        Default::default(),
                    ));
                    (true, String::new())
                }
                _ => (false, "relay unavailable".to_owned()),
            }
        }
        "wake" => {
            // Qianchen Desk: scheduled power-on, sent to a device on the target's LAN.
            let macs = cmd["macs"].as_str().unwrap_or_default().to_owned();
            if macs.is_empty() {
                (false, "no mac".to_owned())
            } else {
                #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
                crate::lan::send_wol_macs(&macs);
                (true, String::new())
            }
        }
        "lock" => {
            #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
            crate::platform::lock_screen();
            (true, String::new())
        }
        "clock_apply" => {
            // Qianchen Desk: the panel's button: time zone, region and time from the VPN exit again.
            #[cfg(windows)]
            let r = if crate::platform::is_installed() {
                crate::qianchen_clock::apply_now();
                (true, String::new())
            } else {
                (false, "not installed".to_owned())
            };
            #[cfg(not(windows))]
            let r = (false, "Windows only".to_owned());
            r
        }
        _ => (false, format!("unknown action {action}")),
    };
    *QC_ACK.lock().unwrap() = Some(json!({ "cid": cid, "ok": ok, "msg": msg, "hash": hash }));
}

fn heartbeat_url() -> String {
    let url = crate::common::get_api_server(
        Config::get_option("api-server"),
        Config::get_option("custom-rendezvous-server"),
    );
    if url.is_empty() || crate::is_public(&url) {
        return "".to_owned();
    }
    format!("{}/api/heartbeat", url)
}

const BLOCKED_CONFIG_OPTIONS: &[&str] = &[
    // Server endpoints and trust.
    keys::OPTION_CUSTOM_RENDEZVOUS_SERVER,
    "rendezvous-servers",
    keys::OPTION_API_SERVER,
    keys::OPTION_RELAY_SERVER,
    keys::OPTION_KEY,
    keys::OPTION_ICE_SERVERS,
    // Transport security.
    keys::OPTION_ALLOW_INSECURE_TLS_FALLBACK,
    keys::OPTION_ALLOW_WEBSOCKET,
    keys::OPTION_WEBSOCKET_PORT,
    // Authentication and credentials.
    "2fa",
    "bot",
    keys::OPTION_PRESET_ADDRESS_BOOK_PASSWORD,
    keys::OPTION_ENABLE_TRUSTED_DEVICES,
    keys::OPTION_TRUSTED_DEVICE_EXPIRATION,
    // Deployment and address book metadata.
    keys::OPTION_PRESET_ADDRESS_BOOK_NAME,
    keys::OPTION_PRESET_ADDRESS_BOOK_TAG,
    keys::OPTION_PRESET_ADDRESS_BOOK_ALIAS,
    keys::OPTION_PRESET_ADDRESS_BOOK_NOTE,
    keys::OPTION_PRESET_DEVICE_NAME,
    keys::OPTION_PRESET_DEVICE_USERNAME,
    keys::OPTION_PRESET_NOTE,
    // Recording location and service state.
    keys::OPTION_WINDOWS_SERVICE_VIDEO_SAVE_DIRECTORY,
    "stop-service",
    "reg_recovery",
];

fn filter_config_options(options: &mut HashMap<String, String>) {
    let rejected: Vec<_> = BLOCKED_CONFIG_OPTIONS
        .iter()
        .copied()
        .filter(|key| options.contains_key(*key))
        .collect();
    if !rejected.is_empty() {
        hbb_common::throttled_log!(
            crate::common::API_LOG_INTERVAL,
            warn,
            "Rejected heartbeat strategy options: {rejected:?}"
        );
    }
    options.retain(|key, _| !BLOCKED_CONFIG_OPTIONS.contains(&key.as_str()));
}

async fn handle_config_options(
    mut config_options: HashMap<String, String>,
) -> hbb_common::ResultType<()> {
    filter_config_options(&mut config_options);
    let mut options = Config::get_options();
    let default_settings = config::DEFAULT_SETTINGS.read().unwrap().clone();
    config_options
        .iter()
        .map(|(k, v)| {
            // Priority: user config > default advanced options.
            // Only when default advanced options are also empty, remove user option (fallback to built-in default);
            // otherwise insert an empty value so user config remains present.
            if v.is_empty() && default_settings.get(k).map_or("", |v| v).is_empty() {
                options.remove(k);
            } else {
                options.insert(k.to_string(), v.to_string());
            }
        })
        .count();
    if crate::trusted_devices::config::changes_authentication(&options) {
        let current = Config::get_options();
        let mut non_auth_options = options.clone();
        for key in [
            "2fa",
            keys::OPTION_ENABLE_TRUSTED_DEVICES,
            keys::OPTION_TRUSTED_DEVICE_EXPIRATION,
        ] {
            match current.get(key) {
                Some(value) => {
                    non_auth_options.insert(key.to_owned(), value.clone());
                }
                None => {
                    non_auth_options.remove(key);
                }
            }
        }
        // Authentication update failures must not block unrelated strategy options.
        Config::set_options(non_auth_options);
        return crate::trusted_devices::config::update_options(options).await;
    }
    Config::set_options(options);
    Ok(())
}

#[allow(unused)]
#[cfg(not(any(target_os = "ios")))]
pub fn is_pro() -> bool {
    PRO.lock().unwrap().clone()
}

// Fire-and-forget by design: the switch flow must not block on this POST.
// If the device clock is outside the server's accepted window, the server
// returns its current Unix time and this task re-signs and retries once.
#[cfg(feature = "flutter")]
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn register_switch_grant(switch_uuid: String) {
    tokio::spawn(async move {
        let api_server = crate::ui_interface::get_api_server();
        if api_server.is_empty() || crate::is_public(&api_server) {
            return;
        }
        use hbb_common::sodiumoxide::crypto::{hash::sha256, sign};
        let switch_code = crate::encode64(sha256::hash(switch_uuid.as_bytes()).0);
        let switch_code_verifier = switch_code_verifier(&switch_code);
        let timestamp = (hbb_common::get_time() / 1000).to_string();
        let id = Config::get_id();
        let kp = Config::get_key_pair();
        let Some(sk) = sign::SecretKey::from_slice(&kp.0) else {
            log::error!("Failed to register switch grant: no device key");
            return;
        };
        let url = format!("{}/api/switch-grant", api_server);
        let mut timestamp = timestamp;
        for attempt in 0..2 {
            let signature = sign::sign_detached(
                &switch_grant_signed_msg(&id, &switch_code_verifier, &timestamp),
                &sk,
            );
            let body = json!({
                "id": &id,
                "switch_code_verifier": &switch_code_verifier,
                "timestamp": &timestamp,
                "signature": crate::encode64(signature.to_bytes()),
            })
            .to_string();
            let response = match crate::post_request(url.clone(), body, "").await {
                Ok(response) => response,
                Err(e) => {
                    log::error!("Failed to register switch grant: {}", e);
                    return;
                }
            };
            let response = match serde_json::from_str::<Value>(&response) {
                Ok(response) => response,
                Err(e) => {
                    log::error!("Failed to register switch grant: invalid response: {}", e);
                    return;
                }
            };
            match response.get("accepted").and_then(Value::as_bool) {
                Some(true) => return,
                Some(false) => {}
                None => {
                    log::error!("Failed to register switch grant: missing accepted response");
                    return;
                }
            }
            let Some(server_time) = response["server_time"].as_i64() else {
                log::error!("Failed to register switch grant: rejected by server");
                return;
            };
            if attempt == 0 {
                log::warn!("Switch grant timestamp rejected, retrying with server time");
                timestamp = server_time.to_string();
            } else {
                log::error!("Failed to register switch grant after retrying with server time");
            }
        }
    });
}

#[cfg(feature = "flutter")]
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn switch_code_verifier(switch_code: &str) -> String {
    use hbb_common::sodiumoxide::crypto::hash::sha256;

    let prefix = b"switch-grant-verifier\0";
    let mut msg = Vec::with_capacity(prefix.len() + switch_code.len());
    msg.extend_from_slice(prefix);
    msg.extend_from_slice(switch_code.as_bytes());
    crate::encode64(sha256::hash(&msg).0)
}

#[cfg(feature = "flutter")]
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn switch_grant_signed_msg(id: &str, switch_code_verifier: &str, timestamp: &str) -> Vec<u8> {
    let mut msg =
        Vec::with_capacity(13 + id.len() + 1 + switch_code_verifier.len() + 1 + timestamp.len());
    msg.extend_from_slice(b"switch-grant\0");
    msg.extend_from_slice(id.as_bytes());
    msg.push(0);
    msg.extend_from_slice(switch_code_verifier.as_bytes());
    msg.push(0);
    msg.extend_from_slice(timestamp.as_bytes());
    msg
}

#[cfg(all(
    test,
    feature = "flutter",
    not(any(target_os = "android", target_os = "ios"))
))]
mod tests {
    use super::{switch_code_verifier, switch_grant_signed_msg};

    #[test]
    fn test_switch_code_verifier_is_not_raw_switch_code() {
        let switch_code = "code-abc";
        let verifier = switch_code_verifier(switch_code);
        assert_ne!(verifier, switch_code);
        assert_eq!(verifier, switch_code_verifier(switch_code));
        assert_eq!(
            verifier,
            "dMIn3uiPe77XodFB5IKi7PrKJ7l7+zVquNn0ObSaHQc="
        );
    }

    #[test]
    fn test_switch_grant_signed_msg_layout() {
        let expected: Vec<u8> = [
            &b"switch-grant\0"[..],
            b"id1",
            b"\0",
            b"c1",
            b"\0",
            b"1700000000",
        ]
        .concat();
        assert_eq!(switch_grant_signed_msg("id1", "c1", "1700000000"), expected);
    }
}

#[cfg(test)]
mod strategy_tests {
    use super::{filter_config_options, HashMap};

    #[test]
    fn strategy_cannot_replace_or_clear_server_trust_and_credentials() {
        for value in ["attacker", "Y", "N", ""] {
            let mut options = [
                "custom-rendezvous-server",
                "rendezvous-servers",
                "api-server",
                "relay-server",
                "key",
                "ice-servers",
                "allow-insecure-tls-fallback",
                "allow-websocket",
                "websocket-port",
                "2fa",
                "bot",
                "preset-address-book-password",
                "enable-trusted-devices",
                "trusted-device-expiration-days",
                "preset-address-book-name",
                "preset-address-book-tag",
                "preset-address-book-alias",
                "preset-address-book-note",
                "preset-device-name",
                "preset-device-username",
                "preset-note",
                "windows-service-video-save-directory",
                "stop-service",
                "reg_recovery",
            ]
            .into_iter()
            .map(|key| (key.to_owned(), value.to_owned()))
            .collect::<HashMap<_, _>>();
            options.insert("enable-clipboard".to_owned(), "N".to_owned());
            options.insert("allow-auto-disconnect".to_owned(), String::new());
            filter_config_options(&mut options);
            assert_eq!(
                options,
                HashMap::from([
                    ("enable-clipboard".to_owned(), "N".to_owned()),
                    ("allow-auto-disconnect".to_owned(), String::new()),
                ])
            );
        }
    }

    #[test]
    fn existing_and_unknown_policy_options_are_preserved() {
        let policy_keys = [
            // Existing server strategy options.
            "access-mode",
            "enable-keyboard",
            "enable-remote-printer",
            "enable-clipboard",
            "enable-file-transfer",
            "enable-audio",
            "enable-terminal",
            "enable-tunnel",
            "enable-remote-restart",
            "enable-record-session",
            "enable-block-input",
            "enable-privacy-mode",
            "enable-camera",
            "allow-remote-config-modification",
            "approve-mode",
            "verification-method",
            "temporary-password-length",
            "allow-numeric-one-time-password",
            "allow-hide-cm",
            "enable-lan-discovery",
            "direct-server",
            "direct-access-port",
            "whitelist",
            "id-whitelist",
            "allow-auto-disconnect",
            "auto-disconnect-timeout",
            "allow-remove-wallpaper",
            // Security policy controls.
            "allow-only-conn-window-open",
            "allow-scope-violation-close",
            "allow-scope-violation-alarm",
            // Future strategy option.
            "future-strategy-option",
        ];
        for value in ["Y", "N", ""] {
            let mut options: HashMap<_, _> = policy_keys
                .into_iter()
                .map(|key| (key.to_owned(), value.to_owned()))
                .collect();
            let expected = options.clone();
            filter_config_options(&mut options);
            assert_eq!(options, expected);
        }
    }
}
