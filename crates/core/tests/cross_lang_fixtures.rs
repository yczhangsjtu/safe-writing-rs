use std::fs;
use std::path::PathBuf;

use safe_writing_core::data_structures::{ChatMessage, Passage, PlainText};
use safe_writing_core::{AppCore, FileMode, config::Config};

fn fixture_dirs() -> (PathBuf, PathBuf) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    (
        root.join("mobile/test/fixtures"),
        root.join("crates/core/tests/fixtures"),
    )
}

#[test]
fn rust_fixtures_roundtrip_and_export_for_dart() {
    let (mobile_fixtures, _) = fixture_dirs();
    fs::create_dir_all(&mobile_fixtures).unwrap();

    // Two-passage article with Chinese Markdown and an embedded image.
    let mut art = PlainText::from_passages_images(
        vec![
            Passage::new(
                0,
                "第一章 雾夜".to_string(),
                "# 雾夜\n\n正文 **粗体** 与 *斜体*。\n\n![插图]({digest})".to_string(),
            ),
            Passage::new(
                1,
                "第二章 黎明".to_string(),
                "第二段内容：$E = mc^2$\n\n- 列表一\n- 列表二".to_string(),
            ),
        ],
        vec![b"\x89PNG\r\n\x1a\n-fake-but-stable-image-bytes".to_vec()],
    );
    let digest = safe_writing_core::state::sha256_hex(art.images().first().unwrap());
    art.set_content(
        0,
        format!("# 雾夜\n\n正文 **粗体** 与 *斜体*。\n\n![插图]({digest})"),
    );
    let art_enc = art.encrypt("桌面测试pw!");
    assert_eq!(art_enc.lines().count(), 3);

    let chat_msgs = vec![
        ChatMessage {
            id: 10,
            timestamp: 1767225601,
            content: "第一条 **加粗消息**".to_string(),
        },
        ChatMessage {
            id: 12,
            timestamp: 1767225660,
            content: "第二行\n\n- 子项".to_string(),
        },
    ];
    let chat = PlainText::new_chat(14, chat_msgs.clone());
    let chat_enc = chat.encrypt("chat密码456");
    assert_eq!(chat_enc.lines().count(), 3);
    assert!(!chat_enc.contains("CHAT"));

    if std::env::var("SW_REGEN_FIXTURES").is_ok() {
        fs::write(mobile_fixtures.join("rust_article.safe"), &art_enc).unwrap();
        fs::write(mobile_fixtures.join("rust_chat.safe"), &chat_enc).unwrap();
    }

    let art_back = PlainText::decrypt("桌面测试pw!", &art_enc).unwrap();
    assert_eq!(art_back.mode, FileMode::Article);
    assert_eq!(art_back.passages()[0].title, "第一章 雾夜");
    assert_eq!(art_back.images().len(), 1);
    let chat_back = PlainText::decrypt("chat密码456", &chat_enc).unwrap();
    assert_eq!(chat_back.mode, FileMode::Chat);
    assert_eq!(chat_back.chat_messages, chat_msgs);
}

#[test]
fn decrypt_dart_generated_fixtures_if_present() {
    let (_, core_fixtures) = fixture_dirs();
    let art_path = core_fixtures.join("dart_article.safe");
    let chat_path = core_fixtures.join("dart_chat.safe");
    if !art_path.exists() || !chat_path.exists() {
        panic!(
            "Dart-generated fixtures missing — run `dart run tool/generate_dart_fixtures.dart` in mobile/ first"
        );
    }
    let mut tmp_core = AppCore::with_config_path(
        Config {
            data_dir: std::env::temp_dir().to_string_lossy().into_owned(),
            ..Default::default()
        },
        std::env::temp_dir().join("unused-cross-cfg.toml"),
    );
    let _ = &mut tmp_core;

    let art_text = fs::read_to_string(art_path).unwrap();
    let art = PlainText::decrypt("Dart侧密码A", &art_text).expect("Rust must decrypt Dart article");
    assert_eq!(art.mode, FileMode::Article);
    assert_eq!(art.passages().len(), 2);
    assert_eq!(art.passages()[1].title, "第二篇");
    assert_eq!(art.images().len(), 1);

    let chat_text = fs::read_to_string(chat_path).unwrap();
    let chat = PlainText::decrypt("Dart侧密码B", &chat_text).expect("Rust must decrypt Dart chat");
    assert_eq!(chat.mode, FileMode::Chat);
    assert_eq!(chat.chat_messages.len(), 2);
    assert_eq!(
        chat.chat_messages[1].content,
        "Dart 发出的 **Markdown** 消息"
    );
    assert_eq!(chat.next_id, 22);
}
