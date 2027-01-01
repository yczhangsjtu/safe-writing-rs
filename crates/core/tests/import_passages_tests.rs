use safe_writing_core::data_structures::{FileMode, Passage, PlainText};
use safe_writing_core::state::sha256_hex;
use safe_writing_core::{AppCore, config::Config};

#[test]
fn import_passages_inserts_after_selected_in_source_order_and_copies_referenced_images() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let mut core = AppCore::with_config_path(
        Config {
            data_dir: dir.to_string_lossy().into_owned(),
            ..Default::default()
        },
        dir.join("config.toml"),
    );

    let img_used = b"PNG-BYTES-REFERENCED".to_vec();
    let img_unused = b"PNG-BYTES-UNREFERENCED".to_vec();
    let digest_used = sha256_hex(&img_used);
    let src = PlainText::from_passages_images(
        vec![
            Passage::new(0, "源一".into(), "源一正文".into()),
            Passage::new(
                1,
                "源二带图".into(),
                format!("源二正文 ![图]({digest_used})"),
            ),
            Passage::new(2, "源三".into(), "源三正文".into()),
            Passage::new(
                3,
                "源四".into(),
                format!("未选中的图 ![u]({})", sha256_hex(&img_unused)),
            ),
        ],
        vec![img_used.clone(), img_unused.clone()],
    );
    std::fs::write(dir.join("源文件.safe"), src.encrypt("src-pw")).unwrap();

    // Non-mutating read + decrypt must leave target session intact.
    let target_pt = PlainText::from_passages(
        ["目标A", "目标B", "目标C"]
            .iter()
            .enumerate()
            .map(|(i, t)| Passage::new(i, (*t).into(), format!("{t}内容")))
            .collect(),
    );
    std::fs::write(dir.join("目标文件.safe"), target_pt.encrypt("cur-pw")).unwrap();
    core.open_and_decrypt("目标文件", "cur-pw").unwrap();
    core.set_current_passage(1).unwrap();

    let opened = core.open_file("源文件").unwrap();
    let ct = opened.ciphertext.unwrap();
    assert!(PlainText::decrypt("bad-pw", &ct).is_err());
    assert_eq!(core.get_current_file().unwrap(), "目标文件");
    assert_eq!(core.get_passages().unwrap().len(), 3);

    let decrypted = PlainText::decrypt("src-pw", &ct).unwrap();
    assert_eq!(core.get_current_file().unwrap(), "目标文件");
    assert_eq!(core.get_current_passage_index().unwrap(), 1);

    // Unsorted, duplicated selection -> ascending source order inserted after index 1.
    let n = core
        .import_passages_after_current(&decrypted, &[2, 0, 2])
        .unwrap();
    assert_eq!(n, 2);
    let titles: Vec<String> = core
        .get_passages()
        .unwrap()
        .iter()
        .map(|p| p.title.clone())
        .collect();
    assert_eq!(titles, vec!["目标A", "目标B", "源一", "源三", "目标C"]);
    assert_eq!(core.get_current_passage_index().unwrap(), 1);
    assert!(core.is_dirty().unwrap());
    assert_eq!(
        core.images().unwrap().len(),
        0,
        "no images in unselected passages"
    );

    // Import passage with image -> referenced image bytes copied and URL unchanged.
    let n2 = core
        .import_passages_after_current(&decrypted, &[1])
        .unwrap();
    assert_eq!(n2, 1);
    assert_eq!(core.get_images().unwrap().len(), 1);
    assert_eq!(
        core.image_bytes_by_digest(&digest_used),
        Some(img_used.as_slice())
    );
    let all = core.get_passages().unwrap();
    assert!(all.iter().any(|p| p.content.contains(&digest_used)));

    // Roundtrip through encryption & fresh decrypt preserves imported passages and images.
    core.encrypt_and_save().unwrap();
    let saved_ct = std::fs::read_to_string(dir.join("目标文件.safe")).unwrap();
    let roundtrip = PlainText::decrypt("cur-pw", &saved_ct).unwrap();
    assert_eq!(roundtrip.passages().len(), 6);
    assert_eq!(roundtrip.images().len(), 1);
}

#[test]
fn import_passages_rejects_chat_source_or_target_and_empty_selection_noop() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let mut core = AppCore::with_config_path(
        Config {
            data_dir: dir.to_string_lossy().into_owned(),
            ..Default::default()
        },
        dir.join("config.toml"),
    );
    core.create_file("文章", "pw").unwrap();
    core.open_and_decrypt("文章", "pw").unwrap();
    core.add_passage("第一章").unwrap();

    let chat_pt = PlainText::new_chat(1, vec![]);
    assert!(core.import_passages_after_current(&chat_pt, &[0]).is_err());

    let art = PlainText::from_passages(vec![Passage::new(0, "X".into(), "Y".into())]);
    assert_eq!(core.import_passages_after_current(&art, &[]).unwrap(), 0);
    assert_eq!(
        core.get_passages().unwrap().len(),
        1,
        "empty selection is no-op"
    );

    core.close_file().unwrap();
    assert!(core.import_passages_after_current(&art, &[0]).is_err());

    core.create_file_with_mode("聊天", "pw", FileMode::Chat)
        .unwrap();
    core.open_and_decrypt("聊天", "pw").unwrap();
    assert!(core.import_passages_after_current(&art, &[0]).is_err());
}

#[test]
fn wrong_password_and_inner_format_errors_are_cryptographically_distinct() {
    use aes::cipher::{BlockEncryptMut, KeyIvInit, block_padding::Pkcs7};
    use hmac::{Hmac, Mac};
    use safe_writing_core::cipher::key_derive;
    use safe_writing_core::encode::base64_encode;

    // Non-3-line file returns DecryptionFail before any password check.
    let two_line = "aGVsbG8=\nd29ybGQ=";
    assert!(matches!(
        PlainText::decrypt("any-pw", two_line),
        Err(safe_writing_core::Error::DecryptionFail)
    ));

    // Encrypt non-standard inner text (contains '-' and non-base64 segments) with a valid key+HMAC.
    let raw_inner = b"hell-world";
    let key = key_derive("right-pw");
    let iv = [3u8; 16];
    let enc = cbc::Encryptor::<aes::Aes128>::new(&key.into(), &iv.into())
        .encrypt_padded_vec_mut::<Pkcs7>(raw_inner);
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(&key).unwrap();
    mac.update(&enc);
    let ct3 = format!(
        "{}\n{}\n{}",
        base64_encode(iv),
        base64_encode(&enc),
        base64_encode(mac.finalize().into_bytes())
    );

    // Wrong password fails HMAC -> MacFail (never InvalidUTF8).
    assert!(matches!(
        PlainText::decrypt("wrong-pw", &ct3),
        Err(safe_writing_core::Error::MacFail(_))
    ));
    // Right password passes HMAC, then fails passage base64->UTF-8 decode ("hell" -> 0x85e965).
    assert!(matches!(
        PlainText::decrypt("right-pw", &ct3),
        Err(safe_writing_core::Error::InvalidUTF8)
    ));
}
