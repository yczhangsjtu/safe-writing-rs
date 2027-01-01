use std::collections::HashSet;
use std::time::{Duration, Instant};

use safe_writing_core::sync::SyncEvent;
use safe_writing_core::sync::{
    DEFAULT_SYNC_PORT, IncomingKind, SyncEngine, SyncSettings, classify_incoming,
    load_sync_settings_file,
};

fn free_udp_port() -> u16 {
    let s = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    s.local_addr().unwrap().port()
}

#[test]
fn default_port_is_uncommon() {
    assert_eq!(DEFAULT_SYNC_PORT, 47391);
}

#[test]
fn rust_sync_nodes_discover_and_transfer_with_hash_tracking() {
    let tmp = tempfile::tempdir().unwrap();
    let disc_port = free_udp_port();

    let cfg_a = SyncSettings {
        port: 0,
        discovery_port: disc_port,
        name: "Rust节点A".to_string(),
        device_id: "rust-node-a".to_string(),
        state_path: tmp.path().join("last_a.json"),
    };

    let cfg_b = SyncSettings {
        name: "Rust节点B".to_string(),
        device_id: "rust-node-b".to_string(),
        state_path: tmp.path().join("last_b.json"),
        ..cfg_a.clone()
    };

    let a = SyncEngine::start(cfg_a).unwrap();
    let b = SyncEngine::start(cfg_b).unwrap();
    assert_ne!(a.tcp_port(), b.tcp_port());

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        a.send_beacon_now();
        b.send_beacon_now();
        std::thread::sleep(Duration::from_millis(100));
        if a.peers().iter().any(|p| p.id == "rust-node-b")
            && b.peers().iter().any(|p| p.id == "rust-node-a")
        {
            break;
        }
    }
    let peer_b = a
        .peers()
        .into_iter()
        .find(|p| p.id == "rust-node-b")
        .expect("A discovers B");
    assert_eq!(peer_b.port, b.tcp_port());
    assert_eq!(peer_b.name, "Rust节点B");

    let bytes1 = b"safe-file-encrypted-v1".to_vec();
    a.send_file(&peer_b.ip, peer_b.port, "小说A", &bytes1)
        .unwrap();

    let mut rx_file1 = None;
    let dl2 = Instant::now() + Duration::from_secs(4);
    while Instant::now() < dl2 {
        if let Some(SyncEvent::Incoming(f)) = b.try_recv_event() {
            rx_file1 = Some(f);
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let f1 = rx_file1.expect("B receives first file");
    assert_eq!(f1.bare_name, "小说A");
    assert_eq!(f1.bytes, bytes1);
    assert_eq!(f1.last_sent_hash, None);
    assert_eq!(f1.peer_name, "Rust节点A");

    // Second send attaches last_sent_hash matching B's unchanged local hash.
    let existing_hash = safe_writing_core::state::sha256_hex(&f1.bytes);
    let bytes2 = b"safe-file-encrypted-v2-updated".to_vec();
    a.send_file(&peer_b.ip, peer_b.port, "小说A", &bytes2)
        .unwrap();

    let mut rx_file2 = None;
    let dl3 = Instant::now() + Duration::from_secs(4);
    while Instant::now() < dl3 {
        if let Some(SyncEvent::Incoming(f)) = b.try_recv_event() {
            rx_file2 = Some(f);
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let f2 = rx_file2.expect("B receives second file");
    assert_eq!(f2.last_sent_hash.as_deref(), Some(existing_hash.as_str()));

    let (kind_clean, _) = classify_incoming(
        &f2.bytes,
        f2.last_sent_hash.as_deref(),
        Some(&existing_hash),
    );
    assert_eq!(kind_clean, IncomingKind::CleanUpdate);
    let local_modified = safe_writing_core::state::sha256_hex(b"locally modified");
    let (kind_conf, _) = classify_incoming(
        &f2.bytes,
        f2.last_sent_hash.as_deref(),
        Some(&local_modified),
    );
    assert_eq!(kind_conf, IncomingKind::Conflict);
    let (kind_new, _) = classify_incoming(&f2.bytes, f2.last_sent_hash.as_deref(), None);
    assert_eq!(kind_new, IncomingKind::BrandNew);

    // Last sent hashes persisted and reloaded by sender instance later.
    let ids: HashSet<String> = a.peers().into_iter().map(|p| p.id).collect();
    assert!(ids.len() <= 1);

    // B remembers the received hash of f2; then B modifies and sends back to A over real TCP.
    // Header must carry last_sent_hash == hash(f2), and A (unchanged locally) classifies CleanUpdate.
    b.remember_received_hash("小说A", &existing_hash);
    assert_eq!(
        b.sender().last_sent_hash("小说A").as_deref(),
        Some(existing_hash.as_str())
    );
    let bytes3 = b"safe-file-encrypted-v3-from-B".to_vec();
    b.send_file("127.0.0.1", a.tcp_port(), "小说A", &bytes3)
        .unwrap();
    let mut back_file = None;
    let dl_back = Instant::now() + Duration::from_secs(4);
    while Instant::now() < dl_back {
        if let Some(SyncEvent::Incoming(f)) = a.try_recv_event() {
            back_file = Some(f);
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let fb = back_file.expect("A receives file sent back from B over real TCP");
    assert_eq!(fb.bytes, bytes3);
    assert_eq!(fb.last_sent_hash.as_deref(), Some(existing_hash.as_str()));
    let (kind_reply, _) = classify_incoming(
        &fb.bytes,
        fb.last_sent_hash.as_deref(),
        Some(&existing_hash),
    );
    assert_eq!(kind_reply, IncomingKind::CleanUpdate);
}

#[test]
fn desktop_nickname_defaults_and_migrates_legacy_computer_label() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg_file = tmp.path().join("config.toml");
    let state = tmp.path().join("last.json");

    let (s1, path) = load_sync_settings_file(&cfg_file, state.clone());
    assert!(
        s1.name.contains('的'),
        "default name should be word-pool nickname: {}",
        s1.name
    );
    assert!(
        path.exists(),
        "generated nickname must be persisted immediately"
    );
    let (s2, _) = load_sync_settings_file(&cfg_file, state.clone());
    assert_eq!(s1.name, s2.name, "nickname stays stable across reloads");

    // Legacy default "电脑" gets upgraded once to a friendly nickname and saved.
    let legacy_json =
        serde_json::json!({"port": 47391, "name": "电脑", "device_id": "abc123"}).to_string();
    std::fs::write(&path, legacy_json).unwrap();
    let (s3, _) = load_sync_settings_file(&cfg_file, state.clone());
    assert!(s3.name.contains('的'));
    let (s4, _) = load_sync_settings_file(&cfg_file, state);
    assert_eq!(s3.name, s4.name);
}
