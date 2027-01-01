use aes::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit, block_padding::Pkcs7};
use hmac::{Hmac, Mac};
use rand::{RngCore, SeedableRng, rngs::StdRng};

use crate::{
    data_structures::{CHAT_MAGIC, ChatWire, IMAGE_SEP, Passage, PlainText},
    encode::{base64_decode, base64_decode_to_bytes, base64_encode},
    error::Error,
};

pub fn key_derive(password: &str) -> [u8; 16] {
    let mut out = [0u8; 16];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password.as_bytes(), b"safe_write", 100, &mut out);
    out
}

pub fn encrypt(password: &str, data: &PlainText) -> String {
    let data = data.encode();
    let key = key_derive(password);

    let mut iv = [0u8; 16];
    StdRng::from_os_rng().fill_bytes(&mut iv);

    let encrypted = cbc::Encryptor::<aes::Aes128>::new(&key.into(), &iv.into())
        .encrypt_padded_vec_mut::<Pkcs7>(&data);
    let mut mac =
        Hmac::<sha2::Sha256>::new_from_slice(&key).expect("HMAC can take key of any size");
    mac.update(encrypted.as_slice());

    base64_encode(iv)
        + "\n"
        + &base64_encode(encrypted)
        + "\n"
        + &base64_encode(mac.finalize().into_bytes())
}

pub fn decrypt(password: &str, iv: &str, data: &str, mac: &str) -> Result<PlainText, Error> {
    let key = key_derive(password);
    let iv = base64_decode_to_bytes(iv)?;
    let data = base64_decode_to_bytes(data)?;
    let mac = base64_decode_to_bytes(mac)?;
    let mut mac_calculated =
        Hmac::<sha2::Sha256>::new_from_slice(&key).expect("HMAC can take key of any size");
    mac_calculated.update(data.as_slice());
    mac_calculated.verify_slice(&mac).map_err(Error::MacFail)?;

    let (plaintext, images) = cbc::Decryptor::<aes::Aes128>::new(&key.into(), iv.as_slice().into())
        .decrypt_padded_vec_mut::<Pkcs7>(&data)
        .map_err(|_| Error::DecryptionFail)
        .and_then(|s| {
            let (plaintext, images) =
                if let Some((i, _)) = s.iter().enumerate().find(|(_, b)| *b == &IMAGE_SEP) {
                    let (plaintext, images) = s.split_at(i);
                    let images = &images[1..];
                    (plaintext.to_vec(), images.to_vec())
                } else {
                    (s, vec![])
                };
            let plaintext = String::from_utf8(plaintext).map_err(|_| Error::InvalidUTF8)?;
            Ok((plaintext, images))
        })?;

    let images = if images.is_empty() {
        vec![]
    } else {
        if images.len() < size_of::<u32>() {
            return Err(Error::InvalidImageFormat);
        }
        let num_images = u32::from_le_bytes(
            images[0..4]
                .try_into()
                .map_err(|_| Error::InvalidImageFormat)?,
        );

        let mut splitted_images = Vec::with_capacity(num_images as usize);

        let mut images = &images[4..];
        for _ in 0..num_images {
            if images.len() < size_of::<u32>() {
                return Err(Error::InvalidImageFormat);
            }
            let image_size = u32::from_le_bytes(
                images[0..4]
                    .try_into()
                    .map_err(|_| Error::InvalidImageFormat)?,
            );
            images = &images[4..];
            if images.len() < image_size as usize {
                return Err(Error::InvalidImageFormat);
            }
            splitted_images.push(images[0..image_size as usize].to_vec());
            images = &images[image_size as usize..];
        }
        splitted_images
    };

    if let Some(rest) = plaintext.strip_prefix(CHAT_MAGIC) {
        let payload_b64 = extract_passages_text(rest);
        let json_bytes = base64_decode_to_bytes(payload_b64)?;
        let wire: ChatWire = serde_json::from_slice(&json_bytes)
            .map_err(|e| Error::FailedToParseJson(e.to_string()))?;
        return Ok(PlainText::new_chat(wire.next_id, wire.messages));
    }

    let passages_text = extract_passages_text(&plaintext);

    if passages_text.is_empty() {
        return Ok(PlainText::new(0, vec![], images));
    }

    let plaintext_encodings: Vec<_> = passages_text.split("|").collect();

    let passages = plaintext_encodings
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let contents: Vec<_> = s.split("-").collect();
            if contents.len() < 2 {
                return Err(Error::InvalidPlaintextFormat);
            }
            let title = contents[0];
            let content = contents[1];
            Ok(Passage::new(
                i,
                base64_decode(title)?,
                base64_decode(content)?,
            ))
        })
        .collect::<Result<Vec<_>, _>>()?;

    Ok(PlainText::new(passages.len(), passages, images))
}

fn extract_passages_text(plaintext: &str) -> &str {
    let mut end = plaintext.len();
    for marker in [":WORKSPACE", ":SESSION", ":FontSize="] {
        if let Some(idx) = plaintext.find(marker) {
            end = end.min(idx);
        }
    }
    &plaintext[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_key_derive_consistency() {
        let key1 = key_derive("test_password");
        let key2 = key_derive("test_password");
        assert_eq!(key1, key2);

        let key3 = key_derive("different_password");
        assert_ne!(key1, key3);
    }

    #[test]
    fn test_encrypt_decrypt_roundtrip() {
        let plaintext = PlainText::from_passages(vec![Passage::new(
            0,
            "Test Title".to_string(),
            "Test Content".to_string(),
        )]);
        let password = "my_password";
        let encrypted = encrypt(password, &plaintext);
        let decrypted = decrypt(
            password,
            encrypted.split("\n").collect::<Vec<_>>()[0],
            encrypted.split("\n").collect::<Vec<_>>()[1],
            encrypted.split("\n").collect::<Vec<_>>()[2],
        )
        .unwrap();
        assert_eq!(plaintext.num_passages(), decrypted.num_passages());
        assert_eq!(plaintext.title_of_passage(0), decrypted.title_of_passage(0));
        assert_eq!(
            plaintext.content_of_passage(0),
            decrypted.content_of_passage(0)
        );
    }

    #[test]
    fn test_decrypt_wrong_password() {
        let plaintext = PlainText::from_passages(vec![Passage::new(
            0,
            "Title".to_string(),
            "Content".to_string(),
        )]);
        let encrypted = encrypt("correct_password", &plaintext);
        let parts: Vec<_> = encrypted.split("\n").collect();
        let result = decrypt("wrong_password", parts[0], parts[1], parts[2]);
        assert!(result.is_err());
    }

    #[test]
    fn test_decrypt_corrupted_mac() {
        let plaintext = PlainText::from_passages(vec![Passage::new(
            0,
            "Title".to_string(),
            "Content".to_string(),
        )]);
        let password = "password";
        let encrypted = encrypt(password, &plaintext);
        let parts: Vec<_> = encrypted.split("\n").collect();
        // Completely corrupt the MAC by replacing all characters
        let corrupted_mac = "AAAAAAAA"; // Invalid base64 or wrong MAC
        let result = decrypt(password, parts[0], parts[1], corrupted_mac);
        assert!(result.is_err());
    }

    #[test]
    fn test_encrypt_decrypt_empty() {
        let plaintext = PlainText::empty();
        let password = "password";
        let encrypted = encrypt(password, &plaintext);
        let parts: Vec<_> = encrypted.split("\n").collect();
        let decrypted = decrypt(password, parts[0], parts[1], parts[2]).unwrap();
        assert!(decrypted.is_empty());
    }

    fn encrypt_raw_password_bytes(password: &str, raw: &[u8]) -> String {
        use aes::cipher::{BlockEncryptMut, KeyIvInit, block_padding::Pkcs7};
        let key = key_derive(password);
        let mut iv = [0u8; 16];
        iv[0] = 7;
        let encrypted = cbc::Encryptor::<aes::Aes128>::new(&key.into(), &iv.into())
            .encrypt_padded_vec_mut::<Pkcs7>(raw);
        let mut mac = <Hmac<sha2::Sha256> as Mac>::new_from_slice(&key).unwrap();
        mac.update(&encrypted);
        format!(
            "{}\n{}\n{}",
            base64_encode(iv),
            base64_encode(&encrypted),
            base64_encode(mac.finalize().into_bytes())
        )
    }

    #[test]
    fn test_decrypt_legacy_shapes_with_images() {
        let title = base64_encode(b"Legacy Title");
        let body = base64_encode(b"Legacy Body");
        let passages = format!("{}-{}", title, body);
        let ws_b64 = base64_encode(b"{\"characters\":[{\"broken json\":");
        let sess_b64 = base64_encode(b"[{\"id\":1,\"role\":\"user\"}]");

        let shapes = vec![
            format!(
                "{}:WORKSPACE{}:SESSION{}:FontSize=24",
                passages, ws_b64, sess_b64
            ),
            format!("{}:SESSION{}:FontSize=24", passages, sess_b64),
            format!("{}:FontSize=24", passages),
            passages.clone(),
            ":WORKSPACE!!!not-base64:SESSION{also not json:FontSize=24".to_string(),
        ];

        for text in shapes {
            let mut raw = text.as_bytes().to_vec();
            raw.push(IMAGE_SEP);
            raw.extend_from_slice(&1u32.to_le_bytes());
            raw.extend_from_slice(&3u32.to_le_bytes());
            raw.extend_from_slice(&[0x88, 0xff, 0x00]);

            let enc = encrypt_raw_password_bytes("pw", &raw);
            let pt = PlainText::decrypt("pw", &enc).unwrap();
            assert_eq!(pt.num_images(), 1);
            assert_eq!(pt.images()[0], vec![0x88, 0xff, 0x00]);
            if text.starts_with(":WORKSPACE") {
                assert!(pt.is_empty());
            } else {
                assert_eq!(pt.num_passages(), 1);
                assert_eq!(pt.title_of_passage(0), Some("Legacy Title".to_string()));
                assert_eq!(pt.content_of_passage(0), Some(&"Legacy Body".to_string()));
            }
        }
    }
}
