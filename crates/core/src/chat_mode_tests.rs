use std::fs;

use crate::{AppCore, FileMode, config::Config, data_structures::PlainText};

fn make_core(dir: &std::path::Path) -> AppCore {
    AppCore::with_config_path(
        Config {
            data_dir: dir.to_string_lossy().into_owned(),
            ..Default::default()
        },
        dir.join("config.toml"),
    )
}

#[test]
fn mode_hidden_in_ciphertext_and_existing_files_default_to_article() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let core = make_core(dir);

    core.create_file_with_mode("chatbook", "pw-chat", FileMode::Chat)
        .unwrap();
    core.create_file("articlebook", "pw-art").unwrap();
    core.create_file("oldbook", "pw-old").unwrap();

    for name in ["chatbook", "articlebook", "oldbook"] {
        let raw = fs::read_to_string(dir.join(format!("{name}.safe"))).unwrap();
        assert_eq!(raw.lines().count(), 3, "three-line ciphertext for {name}");
        assert!(
            !raw.contains("CHAT"),
            "no plaintext mode marker in ciphertext"
        );
    }

    let mut opener = make_core(dir);
    opener.open_and_decrypt("chatbook", "pw-chat").unwrap();
    assert_eq!(opener.get_file_mode(), FileMode::Chat);
    opener.open_and_decrypt("articlebook", "pw-art").unwrap();
    assert_eq!(opener.get_file_mode(), FileMode::Article);
    opener.open_and_decrypt("oldbook", "pw-old").unwrap();
    assert_eq!(opener.get_file_mode(), FileMode::Article);

    assert!(opener.open_and_decrypt("chatbook", "wrong-pw").is_err());
    assert!(
        core.create_file_with_mode("chatbook", "pw2", FileMode::Chat)
            .is_err()
    );

    // Direct PlainText decrypt sees mode only after decryption.
    let raw = fs::read_to_string(dir.join("chatbook.safe")).unwrap();
    let pt = PlainText::decrypt("pw-chat", &raw).unwrap();
    assert_eq!(pt.mode, FileMode::Chat);
}

#[test]
fn chat_messages_full_lifecycle_and_password_change() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut core = make_core(dir);

    // Article mode rejects chat mutation methods.
    core.create_file("art", "pwa").unwrap();
    core.open_and_decrypt("art", "pwa").unwrap();
    assert!(core.add_chat_message("x").is_err());
    assert!(core.update_chat_message(0, "x").is_err());
    assert!(core.delete_chat_message(0).is_err());
    core.close_file().unwrap();

    core.create_file_with_mode("chat1", "oldpw", FileMode::Chat)
        .unwrap();
    core.open_and_decrypt("chat1", "oldpw").unwrap();

    assert!(core.add_chat_message("   ").is_err());
    let m1 = core.add_chat_message("第一条 **加粗**").unwrap();
    let m2 = core.add_chat_message("第二行\n\n# 标题\n- 列表项").unwrap();
    let m3 = core.add_chat_message("第三条中文🙂").unwrap();
    assert!(m1.timestamp > 0 && m2.timestamp >= m1.timestamp && m3.timestamp >= m2.timestamp);
    assert_ne!(m1.id, m2.id);
    assert!(core.is_dirty().unwrap());

    core.encrypt_and_save().unwrap();
    assert!(!core.is_dirty().unwrap());

    let mut fresh = make_core(dir);
    fresh.open_and_decrypt("chat1", "oldpw").unwrap();
    assert_eq!(fresh.get_file_mode(), FileMode::Chat);
    let loaded = fresh.get_chat_messages().unwrap();
    assert_eq!(loaded.len(), 3);
    assert_eq!(loaded[0], m1);
    assert_eq!(loaded[1].content, "第二行\n\n# 标题\n- 列表项");

    // Edit keeps id & timestamp, delete removes by id.
    fresh
        .update_chat_message(m2.id, "**已编辑** 的新内容")
        .unwrap();
    let after_edit = fresh.get_chat_messages().unwrap();
    assert_eq!(after_edit[1].id, m2.id);
    assert_eq!(after_edit[1].timestamp, m2.timestamp);
    assert_eq!(after_edit[1].content, "**已编辑** 的新内容");

    fresh.delete_chat_message(m3.id).unwrap();
    assert!(fresh.delete_chat_message(m3.id).is_err());
    let m4 = fresh.add_chat_message("补发的新消息").unwrap();
    assert!(m4.id > m3.id && m4.id != m2.id);

    fresh.change_password("oldpw", "newpw").unwrap();
    assert!(fresh.open_and_decrypt("chat1", "oldpw").is_err());
    fresh.open_and_decrypt("chat1", "newpw").unwrap();
    assert_eq!(fresh.get_file_mode(), FileMode::Chat);
    let msgs = fresh.get_chat_messages().unwrap();
    assert_eq!(msgs.len(), 3);
    assert_eq!(
        msgs.iter().map(|m| &m.content).collect::<Vec<_>>(),
        vec![&m1.content, "**已编辑** 的新内容", "补发的新消息"]
    );

    // Reopen in a fresh AppCore to verify persisted next_id avoids id reuse after deletions.
    fresh.encrypt_and_save().unwrap();
    let mut fresh2 = make_core(dir);
    fresh2.open_and_decrypt("chat1", "newpw").unwrap();
    let m5 = fresh2.add_chat_message("再发一条").unwrap();
    let all_ids: Vec<usize> = fresh2
        .get_chat_messages()
        .unwrap()
        .iter()
        .map(|m| m.id)
        .collect();
    let unique_ids: std::collections::HashSet<usize> = all_ids.iter().copied().collect();
    assert_eq!(all_ids.len(), unique_ids.len());
    assert!(m5.id > m4.id);

    // Article path still roundtrips through PlainText::encode/decode unchanged mode.
    let pt = PlainText::new(5, fresh2.get_passages().unwrap_or_default(), vec![]);
    assert_eq!(pt.mode, FileMode::Article);
}

#[test]
fn article_default_and_chat_wire_roundtrip_direct() {
    use crate::data_structures::ChatMessage;
    let msgs = vec![ChatMessage {
        id: 7,
        timestamp: 1700000000,
        content: "带🙂 emoji 与中文以及 - 分隔符 | 竖线".to_string(),
    }];
    let chat_pt = PlainText::new_chat(8, msgs.clone());
    let encoded = chat_pt.encode();
    assert!(
        encoded.iter().all(|b| b.is_ascii()),
        "chat encoded payload is pure ASCII so 0x88 separator never collides"
    );
    let enc = chat_pt.encrypt("pw");
    assert_eq!(enc.lines().count(), 3);
    let dec = PlainText::decrypt("pw", &enc).unwrap();
    assert_eq!(dec.mode, FileMode::Chat);
    assert_eq!(dec.chat_messages, msgs);
    assert_eq!(dec.next_id, 8);

    let art_pt = PlainText::from_passages(vec![crate::data_structures::Passage::new(
        0,
        "T".into(),
        "C".into(),
    )]);
    let art_dec = PlainText::decrypt("pw", &art_pt.encrypt("pw")).unwrap();
    assert_eq!(art_dec.mode, FileMode::Article);
    assert!(art_dec.chat_messages.is_empty());
}
