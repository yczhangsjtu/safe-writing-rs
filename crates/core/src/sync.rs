//! LAN file-level sync engine for `.safe` notebooks (pure std threads + UDP/TCP).
//! Wire-compatible with the Flutter mobile `SyncEngine`:
//! - UDP beacons on `discovery_port` (default 47392): JSON
//!   `{"app":"safe-writing-sync","v":1,"type":"beacon","id","name","port":<tcp port>}`
//! - TCP frames on user port (default 47391): 4-byte BE header length + UTF-8 JSON header + raw file bytes.
//!   Header: `{"magic":"safe-writing-file-v1","filename":"<bare>","size":N,"file_hash":"<sha256>","last_sent_hash":...}`

use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream, UdpSocket},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use socket2::{Domain, Protocol, SockAddr, Socket, Type};

use crate::{core::validate_filename, state::sha256_hex};

pub const DEFAULT_SYNC_PORT: u16 = 47391;
pub const DEFAULT_DISCOVERY_PORT: u16 = 47392;
const BEACON_APP_TAG: &str = "safe-writing-sync";
const FILE_MAGIC: &str = "safe-writing-file-v1";
const MAX_HEADER_SIZE: usize = 64 * 1024;
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncSettings {
    pub port: u16,
    pub discovery_port: u16,
    pub name: String,
    pub device_id: String,
    pub state_path: PathBuf,
    pub confirm_receive: bool,
}

impl Default for SyncSettings {
    fn default() -> Self {
        Self {
            port: DEFAULT_SYNC_PORT,
            discovery_port: DEFAULT_DISCOVERY_PORT,
            name: default_host_name(),
            device_id: random_device_id(),
            state_path: PathBuf::from("sync_last_sent.json"),
            confirm_receive: false,
        }
    }
}

fn default_host_name() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "电脑".to_string())
}

pub fn random_device_id() -> String {
    let bytes: [u8; 16] = rand::random();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncSettingsFile {
    pub port: u16,
    pub name: String,
    pub device_id: String,
    #[serde(default)]
    pub confirm_receive: bool,
}

pub fn load_sync_settings_file(
    config_file: &Path,
    default_state_path: PathBuf,
) -> (SyncSettings, PathBuf) {
    let dir = config_file
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let settings_file_path = dir.join("sync_settings.json");
    let file_existed = settings_file_path.exists();
    let mut port = DEFAULT_SYNC_PORT;
    let mut name = String::new();
    let mut confirm_receive = false;
    let mut device_id = random_device_id();
    if let Ok(text) = fs::read_to_string(&settings_file_path)
        && let Ok(parsed) = serde_json::from_str::<SyncSettingsFile>(&text)
    {
        if parsed.port > 0 {
            port = parsed.port;
        }
        if !parsed.name.trim().is_empty() {
            name = parsed.name;
        }
        if !parsed.device_id.trim().is_empty() {
            device_id = parsed.device_id;
        }
        confirm_receive = parsed.confirm_receive;
    }
    let need_new_name = name.trim().is_empty() || name == "电脑";
    if need_new_name {
        name = crate::nickname::random_nickname();
    }
    let settings = SyncSettings {
        port,
        discovery_port: DEFAULT_DISCOVERY_PORT,
        name,
        device_id,
        state_path: default_state_path,
        confirm_receive,
    };
    if !file_existed || need_new_name {
        let _ = save_sync_settings_file(&settings_file_path, &settings);
    }
    (settings, settings_file_path)
}

pub fn save_sync_settings_file(path: &Path, settings: &SyncSettings) -> Result<(), String> {
    let data = SyncSettingsFile {
        port: settings.port,
        name: settings.name.clone(),
        device_id: settings.device_id.clone(),
        confirm_receive: settings.confirm_receive,
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(
        path,
        serde_json::to_string_pretty(&data).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerInfo {
    pub id: String,
    pub name: String,
    pub ip: String,
    pub port: u16,
}

impl PeerInfo {
    pub fn key(&self) -> String {
        self.id.clone()
    }
}

#[derive(Debug, Clone)]
pub struct IncomingFile {
    pub bare_name: String,
    pub bytes: Vec<u8>,
    pub file_hash: String,
    pub last_sent_hash: Option<String>,
    pub peer_name: String,
    pub from_ip: String,
}

#[derive(Debug)]
pub struct ReceiveRequestEvent {
    pub id: u64,
    pub bare_name: String,
    pub size: u64,
    pub file_hash: String,
    pub last_sent_hash: Option<String>,
    pub peer_name: String,
    pub from_ip: String,
    pub reply_tx: mpsc::Sender<bool>,
}

#[derive(Debug)]
pub enum SyncEvent {
    PeersChanged(Vec<PeerInfo>),
    Incoming(IncomingFile),
    ReceiveRequest(ReceiveRequestEvent),
    ReceiveRequestClosed(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IncomingKind {
    BrandNew,
    CleanUpdate,
    Conflict,
}

pub fn classify_incoming(
    incoming_bytes: &[u8],
    last_sent_hash: Option<&str>,
    existing_hash: Option<&str>,
) -> (IncomingKind, String) {
    let file_hash = sha256_hex(incoming_bytes);
    let Some(existing) = existing_hash else {
        return (IncomingKind::BrandNew, file_hash);
    };
    let clean_update = last_sent_hash
        .map(|h| h.eq_ignore_ascii_case(existing))
        .unwrap_or(false);
    if clean_update {
        (IncomingKind::CleanUpdate, file_hash)
    } else {
        (IncomingKind::Conflict, file_hash)
    }
}

fn load_last_sent(path: &Path) -> HashMap<String, String> {
    fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<HashMap<String, String>>(&t).ok())
        .unwrap_or_default()
}

fn persist_last_sent(path: &Path, map: &HashMap<String, String>) {
    if let Ok(json) = serde_json::to_string_pretty(map) {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let tmp = path.with_extension("json.tmp");
        if fs::write(&tmp, json).is_ok() {
            let _ = fs::rename(&tmp, path);
        }
    }
}

#[derive(Clone)]
pub struct SyncSender {
    last_sent: Arc<Mutex<HashMap<String, String>>>,
    state_path: PathBuf,
    device_id: String,
}

impl SyncSender {
    pub fn last_sent_hash(&self, bare_name: &str) -> Option<String> {
        self.last_sent
            .lock()
            .ok()
            .and_then(|map| map.get(bare_name).cloned())
    }

    pub fn send_file(
        &self,
        host: &str,
        port: u16,
        bare_name: &str,
        bytes: &[u8],
    ) -> Result<(), String> {
        send_file_with_header(self, host, port, bare_name, bytes)
    }

    fn remember_sent(&self, bare_name: &str, file_hash: &str) {
        if let Ok(mut map) = self.last_sent.lock() {
            map.insert(bare_name.to_string(), file_hash.to_string());
            persist_last_sent(&self.state_path, &map);
        }
    }
}

struct PeerState {
    id: String,
    name: String,
    ip: String,
    port: u16,
    last_seen: Instant,
}

pub struct SyncEngine {
    settings: SyncSettings,
    last_sent: Arc<Mutex<HashMap<String, String>>>,
    peers: Arc<Mutex<HashMap<String, PeerState>>>,
    shutdown: Arc<AtomicBool>,
    confirm_receive: Arc<AtomicBool>,
    event_rx: mpsc::Receiver<SyncEvent>,
    handles: Vec<JoinHandle<()>>,
}

impl SyncEngine {
    pub fn start(settings: SyncSettings) -> Result<Self, String> {
        let last_sent: Arc<Mutex<HashMap<String, String>>> =
            Arc::new(Mutex::new(load_last_sent(&settings.state_path)));
        let peers = Arc::new(Mutex::new(HashMap::<String, PeerState>::new()));
        let (event_tx, event_rx) = mpsc::channel();
        let shutdown = Arc::new(AtomicBool::new(false));
        let confirm_receive = Arc::new(AtomicBool::new(settings.confirm_receive));
        let req_counter = Arc::new(std::sync::atomic::AtomicU64::new(1));
        let mut handles = Vec::new();

        // 1. TCP server on requested port (0 = auto-assign; actual port used in beacons).
        let listener = TcpListener::bind(("0.0.0.0", settings.port))
            .map_err(|e| format!("TCP 端口 {} 绑定失败: {}", settings.port, e))?;
        let tcp_port = listener.local_addr().map_err(|e| e.to_string())?.port();
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let accept_shutdown = shutdown.clone();
        let tx_for_tcp = event_tx.clone();
        let peers_for_tcp = peers.clone();
        let confirm_for_tcp = confirm_receive.clone();
        let counter_for_tcp = req_counter.clone();
        handles.push(thread::spawn(move || {
            while !accept_shutdown.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, addr)) => {
                        let tx = tx_for_tcp.clone();
                        let p = peers_for_tcp.clone();
                        let ip = addr.ip().to_string();
                        let c = confirm_for_tcp.clone();
                        let ctr = counter_for_tcp.clone();
                        thread::spawn(move || handle_tcp_stream(stream, ip, &p, tx, c, ctr));
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(40));
                    }
                    Err(_) => thread::sleep(Duration::from_millis(100)),
                }
            }
        }));

        // 2. UDP discovery listener with SO_REUSEADDR on discovery_port.
        let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))
            .map_err(|e| format!("UDP socket 创建失败: {e}"))?;
        socket
            .set_reuse_address(true)
            .map_err(|e| format!("SO_REUSEADDR 设置失败: {e}"))?;
        socket
            .set_broadcast(true)
            .map_err(|e| format!("广播设置失败: {e}"))?;
        let bind_addr = SocketAddr::V4(SocketAddrV4::new(
            Ipv4Addr::UNSPECIFIED,
            settings.discovery_port,
        ));
        socket
            .bind(&SockAddr::from(bind_addr))
            .map_err(|e| format!("UDP 发现端口 {} 绑定失败: {e}", settings.discovery_port))?;
        socket
            .set_nonblocking(true)
            .map_err(|e| format!("UDP nonblocking 失败: {e}"))?;
        let udp: UdpSocket = socket.into();

        let udp_send = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
        udp_send.set_broadcast(true).map_err(|e| e.to_string())?;
        udp_send.set_nonblocking(true).map_err(|e| e.to_string())?;

        let beacon_shutdown = shutdown.clone();
        let beacon_cfg = settings.clone();
        handles.push(thread::spawn(move || {
            while !beacon_shutdown.load(Ordering::SeqCst) {
                send_beacons(&udp_send, &beacon_cfg, tcp_port);
                for _ in 0..20 {
                    if beacon_shutdown.load(Ordering::SeqCst) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            }
        }));

        let recv_shutdown = shutdown.clone();
        let my_device_id = settings.device_id.clone();
        let peers_for_udp = peers.clone();
        let tx_for_udp = event_tx.clone();
        handles.push(thread::spawn(move || {
            let mut buf = [0u8; 65536];
            let mut last_prune = Instant::now();
            while !recv_shutdown.load(Ordering::SeqCst) {
                match udp.recv_from(&mut buf) {
                    Ok((n, src)) if n > 0 => {
                        process_beacon_bytes(
                            &buf[..n],
                            src.ip(),
                            &my_device_id,
                            &peers_for_udp,
                            &tx_for_udp,
                        );
                    }
                    Ok(_) => {}
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(_) => thread::sleep(Duration::from_millis(50)),
                }
                if last_prune.elapsed() >= Duration::from_millis(800) {
                    prune_peers(&peers_for_udp, &tx_for_udp);
                    last_prune = Instant::now();
                }
                thread::sleep(Duration::from_millis(20));
            }
        }));

        Ok(Self {
            settings: SyncSettings {
                port: tcp_port,
                ..settings
            },
            last_sent,
            peers,
            shutdown,
            confirm_receive,
            event_rx,
            handles,
        })
    }

    pub fn set_confirm_receive(&self, enabled: bool) {
        self.confirm_receive.store(enabled, Ordering::SeqCst);
    }

    pub fn confirm_receive(&self) -> bool {
        self.confirm_receive.load(Ordering::SeqCst)
    }

    pub fn sender(&self) -> SyncSender {
        SyncSender {
            last_sent: self.last_sent.clone(),
            state_path: self.settings.state_path.clone(),
            device_id: self.settings.device_id.clone(),
        }
    }

    pub fn remember_received_hash(&self, bare_name: &str, file_hash: &str) {
        if let Ok(mut map) = self.last_sent.lock() {
            map.insert(bare_name.to_string(), file_hash.to_string());
            persist_last_sent(&self.settings.state_path, &map);
        }
    }

    pub fn send_file(
        &self,
        host: &str,
        port: u16,
        bare_name: &str,
        bytes: &[u8],
    ) -> Result<(), String> {
        self.sender().send_file(host, port, bare_name, bytes)
    }

    pub fn peers(&self) -> Vec<PeerInfo> {
        self.peers
            .lock()
            .map(|map| {
                let mut list: Vec<PeerInfo> = map
                    .values()
                    .map(|p| PeerInfo {
                        id: p.id.clone(),
                        name: p.name.clone(),
                        ip: p.ip.clone(),
                        port: p.port,
                    })
                    .collect();
                list.sort_by(|a, b| a.name.cmp(&b.name));
                list
            })
            .unwrap_or_default()
    }

    pub fn try_recv_event(&self) -> Option<SyncEvent> {
        self.event_rx.try_recv().ok()
    }

    pub fn tcp_port(&self) -> u16 {
        self.settings.port
    }

    pub fn send_beacon_now(&self) {
        if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
            let _ = sock.set_broadcast(true);
            send_beacons(&sock, &self.settings, self.settings.port);
        }
    }
}

impl Drop for SyncEngine {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        for h in self.handles.drain(..) {
            let _ = h.join();
        }
    }
}

fn send_beacons(sock: &UdpSocket, settings: &SyncSettings, tcp_port: u16) {
    let payload = serde_json::json!({
        "app": BEACON_APP_TAG,
        "v": 1,
        "type": "beacon",
        "id": settings.device_id,
        "name": settings.name,
        "port": tcp_port,
    })
    .to_string();
    let bytes = payload.as_bytes();
    let targets = [
        Ipv4Addr::new(255, 255, 255, 255),
        Ipv4Addr::new(127, 0, 0, 1),
    ];
    for ip in targets {
        let _ = sock.send_to(bytes, SocketAddrV4::new(ip, settings.discovery_port));
    }
    for bcast in local_subnet_broadcasts() {
        let _ = sock.send_to(bytes, SocketAddrV4::new(bcast, settings.discovery_port));
    }
}

#[cfg(unix)]
fn local_ipv4_netmasks() -> Vec<(Ipv4Addr, Ipv4Addr)> {
    let mut out = Vec::new();
    unsafe {
        let mut ifaddr: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut ifaddr) != 0 || ifaddr.is_null() {
            return out;
        }
        let mut cur = ifaddr;
        while !cur.is_null() {
            let entry = &*cur;
            if !entry.ifa_addr.is_null()
                && (*entry.ifa_addr).sa_family == libc::AF_INET as libc::sa_family_t
            {
                let sa = &*(entry.ifa_addr as *const libc::sockaddr_in);
                let mask = if entry.ifa_netmask.is_null() {
                    0xffff_ff00u32
                } else {
                    let sm = &*(entry.ifa_netmask as *const libc::sockaddr_in);
                    u32::from_be(sm.sin_addr.s_addr)
                };
                let ip_u32 = u32::from_be(sa.sin_addr.s_addr);
                out.push((Ipv4Addr::from(ip_u32), Ipv4Addr::from(mask)));
            }
            cur = entry.ifa_next;
        }
        libc::freeifaddrs(ifaddr);
    }
    out
}

#[cfg(not(unix))]
fn local_ipv4_netmasks() -> Vec<(Ipv4Addr, Ipv4Addr)> {
    Vec::new()
}

fn local_subnet_broadcasts() -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    for (ip, mask) in local_ipv4_netmasks() {
        if ip.is_loopback() || !is_private_v4(&ip) {
            continue;
        }
        let ip_u = u32::from(ip);
        let mask_u = u32::from(mask);
        if mask_u == 0 {
            continue;
        }
        let bcast = Ipv4Addr::from(ip_u | !mask_u);
        if !out.contains(&bcast) {
            out.push(bcast);
        }
    }
    out
}

fn is_private_v4(ip: &Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 10 || (o[0] == 192 && o[1] == 168) || (o[0] == 172 && (16..=31).contains(&o[1]))
}

fn ip_preference_score(ip: &str, locals: &[(Ipv4Addr, Ipv4Addr)]) -> i32 {
    let Ok(v4) = ip.parse::<Ipv4Addr>() else {
        return -1;
    };
    if v4.is_loopback() {
        return 0;
    }
    let mut score = 10;
    if is_private_v4(&v4) {
        score += 20;
    }
    let ip_u = u32::from(v4);
    for (l_ip, mask) in locals {
        let m = u32::from(*mask);
        if m != 0 && (ip_u & m) == (u32::from(*l_ip) & m) {
            score += 100;
            break;
        }
    }
    score
}

fn process_beacon_bytes(
    data: &[u8],
    from_ip: IpAddr,
    my_id: &str,
    peers: &Arc<Mutex<HashMap<String, PeerState>>>,
    tx: &mpsc::Sender<SyncEvent>,
) {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(data) else {
        return;
    };
    if v.get("app").and_then(|x| x.as_str()) != Some(BEACON_APP_TAG) {
        return;
    }
    let typ = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
    if typ == "ping" {
        return;
    }
    if typ != "beacon" {
        return;
    }
    let Some(id) = v.get("id").and_then(|x| x.as_str()) else {
        return;
    };
    let Some(name) = v.get("name").and_then(|x| x.as_str()) else {
        return;
    };
    let Some(port) = v.get("port").and_then(|x| x.as_u64()) else {
        return;
    };
    if id == my_id || port == 0 || port > 65535 {
        return;
    }
    let ip = from_ip.to_string();
    let locals = local_ipv4_netmasks();
    if let Ok(mut map) = peers.lock() {
        let chosen_ip = match map.get(id) {
            Some(existing)
                if ip_preference_score(&existing.ip, &locals)
                    > ip_preference_score(&ip, &locals) =>
            {
                existing.ip.clone()
            }
            _ => ip,
        };
        map.insert(
            id.to_string(),
            PeerState {
                id: id.to_string(),
                name: name.to_string(),
                ip: chosen_ip,
                port: port as u16,
                last_seen: Instant::now(),
            },
        );
    }
    let list = current_peer_list(peers);
    let _ = tx.send(SyncEvent::PeersChanged(list));
}

fn current_peer_list(peers: &Arc<Mutex<HashMap<String, PeerState>>>) -> Vec<PeerInfo> {
    peers
        .lock()
        .map(|map| {
            let mut list: Vec<PeerInfo> = map
                .values()
                .map(|p| PeerInfo {
                    id: p.id.clone(),
                    name: p.name.clone(),
                    ip: p.ip.clone(),
                    port: p.port,
                })
                .collect();
            list.sort_by(|a, b| a.name.cmp(&b.name));
            list
        })
        .unwrap_or_default()
}

fn prune_peers(peers: &Arc<Mutex<HashMap<String, PeerState>>>, tx: &mpsc::Sender<SyncEvent>) {
    if let Ok(mut map) = peers.lock() {
        let before = map.len();
        map.retain(|_, p| p.last_seen.elapsed() <= Duration::from_secs(9));
        if map.len() != before {
            let mut list: Vec<PeerInfo> = map
                .values()
                .map(|p| PeerInfo {
                    id: p.id.clone(),
                    name: p.name.clone(),
                    ip: p.ip.clone(),
                    port: p.port,
                })
                .collect();
            list.sort_by(|a, b| a.name.cmp(&b.name));
            let _ = tx.send(SyncEvent::PeersChanged(list));
        }
    }
}

fn handle_tcp_stream(
    mut stream: TcpStream,
    from_ip: String,
    peers: &Arc<Mutex<HashMap<String, PeerState>>>,
    tx: mpsc::Sender<SyncEvent>,
    confirm_receive: Arc<AtomicBool>,
    req_counter: Arc<std::sync::atomic::AtomicU64>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let mut len_buf = [0u8; 4];
    if stream.read_exact(&mut len_buf).is_err() {
        return;
    }
    let header_len = u32::from_be_bytes(len_buf) as usize;
    if header_len == 0 || header_len > MAX_HEADER_SIZE {
        return;
    }
    let mut header_bytes = vec![0u8; header_len];
    if stream.read_exact(&mut header_bytes).is_err() {
        return;
    }
    let Ok(header) = serde_json::from_slice::<serde_json::Value>(&header_bytes) else {
        return;
    };
    if header.get("magic").and_then(|x| x.as_str()) != Some(FILE_MAGIC) {
        return;
    }
    let Some(size) = header.get("size").and_then(|x| x.as_u64()) else {
        return;
    };
    if size > MAX_FILE_BYTES {
        return;
    }
    let claimed = header
        .get("file_hash")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_lowercase();
    let Some(raw_name) = header.get("filename").and_then(|x| x.as_str()) else {
        return;
    };
    let bare_name = raw_name
        .strip_suffix(".safe")
        .unwrap_or(raw_name)
        .trim()
        .to_string();
    if validate_filename(&bare_name).is_err() {
        return;
    }
    let last_sent_hash = header
        .get("last_sent_hash")
        .and_then(|x| x.as_str())
        .map(|s| s.to_string());
    let from_id = header.get("from_id").and_then(|x| x.as_str());
    let mut peer_name = from_ip.clone();
    if let Ok(map) = peers.lock() {
        if let Some(fid) = from_id
            && let Some(p) = map.get(fid)
        {
            peer_name = p.name.clone();
        } else {
            for p in map.values() {
                if p.ip == from_ip {
                    peer_name = p.name.clone();
                    break;
                }
            }
        }
    }

    if confirm_receive.load(Ordering::SeqCst) {
        let id = req_counter.fetch_add(1, Ordering::Relaxed);
        let (reply_tx, reply_rx) = mpsc::channel::<bool>();
        let _ = tx.send(SyncEvent::ReceiveRequest(ReceiveRequestEvent {
            id,
            bare_name: bare_name.clone(),
            size,
            file_hash: claimed.clone(),
            last_sent_hash: last_sent_hash.clone(),
            peer_name: peer_name.clone(),
            from_ip: from_ip.clone(),
            reply_tx,
        }));
        let approved = reply_rx
            .recv_timeout(Duration::from_secs(60))
            .unwrap_or(false);
        let _ = tx.send(SyncEvent::ReceiveRequestClosed(id));
        if stream.write_all(&[if approved { 1 } else { 0 }]).is_err() || stream.flush().is_err() {
            return;
        }
        if !approved {
            return;
        }
    } else if stream.write_all(&[1]).is_err() {
        return;
    }

    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let mut file_bytes = vec![0u8; size as usize];
    if stream.read_exact(&mut file_bytes).is_err() {
        return;
    }
    let file_hash = sha256_hex(&file_bytes);
    if file_hash.to_lowercase() != claimed {
        return;
    }
    let _ = tx.send(SyncEvent::Incoming(IncomingFile {
        bare_name,
        bytes: file_bytes,
        file_hash,
        last_sent_hash,
        peer_name,
        from_ip,
    }));
}

fn send_file_with_header(
    sender: &SyncSender,
    host: &str,
    port: u16,
    bare_name: &str,
    bytes: &[u8],
) -> Result<(), String> {
    validate_filename(bare_name).map_err(|e| e.to_string())?;
    let file_hash = sha256_hex(bytes);
    let last_sent_hash = sender.last_sent_hash(bare_name);
    let header = serde_json::json!({
        "magic": FILE_MAGIC,
        "filename": bare_name,
        "size": bytes.len(),
        "file_hash": file_hash,
        "last_sent_hash": last_sent_hash,
        "from_id": sender.device_id,
    })
    .to_string()
    .into_bytes();

    let addr: SocketAddr = format!("{host}:{port}")
        .parse()
        .map_err(|e| format!("地址无效: {e}"))?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(10))
        .map_err(|e| format!("连接失败: {e}"))?;
    stream
        .set_write_timeout(Some(Duration::from_secs(20)))
        .map_err(|e| e.to_string())?;
    stream
        .write_all(&(header.len() as u32).to_be_bytes())
        .and_then(|_| stream.write_all(&header))
        .and_then(|_| stream.flush())
        .map_err(|e| format!("发送请求头失败: {e}"))?;

    stream
        .set_read_timeout(Some(Duration::from_secs(75)))
        .map_err(|e| e.to_string())?;
    let mut ack = [0u8; 1];
    if stream.read_exact(&mut ack).is_err() {
        return Err("等待对方确认接收超时或连接已断开".to_string());
    }
    if ack[0] != 1 {
        return Err("对方拒绝了本次文件接收".to_string());
    }
    stream
        .write_all(bytes)
        .and_then(|_| stream.flush())
        .map_err(|e| format!("发送文件内容失败: {e}"))?;

    sender.remember_sent(bare_name, &file_hash);
    Ok(())
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    #[test]
    fn peer_ip_preference_and_private_ranges() {
        let locals = vec![(
            Ipv4Addr::new(192, 168, 0, 107),
            Ipv4Addr::new(255, 255, 255, 0),
        )];
        assert_eq!(ip_preference_score("127.0.0.1", &locals), 0);
        let vpn_score = ip_preference_score("198.10.0.1", &locals);
        let lan_score = ip_preference_score("192.168.0.50", &locals);
        assert!(lan_score > vpn_score);
        assert!(is_private_v4(&Ipv4Addr::new(10, 1, 2, 3)));
        assert!(is_private_v4(&Ipv4Addr::new(172, 16, 0, 1)));
        assert!(is_private_v4(&Ipv4Addr::new(172, 31, 255, 1)));
        assert!(!is_private_v4(&Ipv4Addr::new(172, 32, 0, 1)));
        assert!(!is_private_v4(&Ipv4Addr::new(198, 10, 0, 1)));
    }
}
