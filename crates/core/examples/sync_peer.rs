use std::io::{BufRead, BufReader, Write};

use safe_writing_core::sync::{SyncEngine, SyncEvent, SyncSettings};

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hex_decode(s: &str) -> Vec<u8> {
    if !s.len().is_multiple_of(2) {
        return Vec::new();
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap_or(0))
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut port = 0u16;
    let mut disc = 47392u16;
    let mut name = "rust-peer".to_string();
    let mut id = "rust-proc-1".to_string();
    let mut state = std::env::temp_dir().join("sw-example-sync-state.json");
    let mut confirm_receive = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--port" => {
                port = args[i + 1].parse().unwrap();
                i += 2;
            }
            "--disc" => {
                disc = args[i + 1].parse().unwrap();
                i += 2;
            }
            "--name" => {
                name = args[i + 1].clone();
                i += 2;
            }
            "--id" => {
                id = args[i + 1].clone();
                i += 2;
            }
            "--state" => {
                state = args[i + 1].clone().into();
                i += 2;
            }
            "--confirm" => {
                confirm_receive = true;
                i += 1;
            }
            _ => i += 1,
        }
    }

    let cfg = SyncSettings {
        port,
        discovery_port: disc,
        name,
        device_id: id,
        state_path: state,
        confirm_receive,
    };

    let engine = match SyncEngine::start(cfg) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("start failed: {e}");
            std::process::exit(2);
        }
    };

    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let _ = writeln!(
        out,
        "{}",
        serde_json::json!({"event":"started","tcp_port":engine.tcp_port()})
    );
    let _ = out.flush();

    let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        for line in BufReader::new(stdin.lock()).lines() {
            match line {
                Ok(l) if !l.trim().is_empty() => {
                    if cmd_tx.send(l.trim().to_string()).is_err() {
                        return;
                    }
                }
                _ => {
                    let _ = cmd_tx.send("quit".to_string());
                    return;
                }
            }
        }
    });

    'outer: loop {
        while let Some(ev) = engine.try_recv_event() {
            let line = match ev {
                SyncEvent::PeersChanged(list) => {
                    let peers: Vec<serde_json::Value> = list
                        .iter()
                        .map(|p| serde_json::json!({"id":p.id,"name":p.name,"ip":p.ip,"port":p.port}))
                        .collect();
                    serde_json::json!({"event":"peers","peers":peers}).to_string()
                }
                SyncEvent::Incoming(f) => serde_json::json!({
                    "event":"incoming",
                    "name": f.bare_name,
                    "bytes_hex": hex_encode(&f.bytes),
                    "hash": f.file_hash,
                    "last_sent": f.last_sent_hash,
                    "peer_name": f.peer_name,
                })
                .to_string(),
                SyncEvent::ReceiveRequest(r) => {
                    let _ = r.reply_tx.send(true);
                    continue;
                }
                SyncEvent::ReceiveRequestClosed(_) => continue,
            };
            let _ = writeln!(out, "{line}");
            let _ = out.flush();
        }

        while let Ok(cmd) = cmd_rx.try_recv() {
            let parts: Vec<&str> = cmd.split_whitespace().collect();
            if parts.first() == Some(&"quit") {
                break 'outer;
            } else if parts.first() == Some(&"beacon") {
                engine.send_beacon_now();
            } else if parts.len() == 5 && parts[0] == "send" {
                let host = parts[1];
                let port: u16 = parts[2].parse().unwrap_or(0);
                let bare_name = String::from_utf8(hex_decode(parts[3])).unwrap_or_default();
                let bytes = hex_decode(parts[4]);
                let result = engine.send_file(host, port, &bare_name, &bytes);
                let _ = writeln!(
                    out,
                    "{}",
                    serde_json::json!({
                        "event":"send_result",
                        "ok": result.is_ok(),
                        "error": result.err(),
                    })
                );
                let _ = out.flush();
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
}
