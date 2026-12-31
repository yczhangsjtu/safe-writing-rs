use std::collections::HashMap;

use sha2::Digest;

use crate::data_structures::PlainText;

pub struct EditorSession {
    pub filename: String,
    pub plaintext: PlainText,
    pub password: String,
    pub current_passage_index: usize,
    pub dirty: bool,
    pub image_digests: HashMap<String, usize>,
}

impl EditorSession {
    pub fn new(filename: String, plaintext: PlainText, password: String) -> Self {
        let mut image_digests = HashMap::new();
        for (i, image) in plaintext.images().iter().enumerate() {
            let digest = sha256_hex(image);
            image_digests.insert(digest, i);
        }
        Self {
            filename,
            plaintext,
            password,
            current_passage_index: 0,
            dirty: false,
            image_digests,
        }
    }
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = sha2::Sha256::new();
    hasher.update(data);
    format!("{:x}", hasher.finalize())
}
