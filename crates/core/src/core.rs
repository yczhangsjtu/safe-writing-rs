use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config::{Config, ensure_data_dir, get_config_file_path, load_or_create_config};
use crate::data_structures::{ChatMessage, FileMode, Passage, PlainText};
use crate::encode::base64_decode_to_bytes;
use crate::error::Error;
use crate::safe_note::load_safe_note_file;
use crate::state::{EditorSession, sha256_hex};

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct OpenFileResult {
    pub filename: String,
    pub is_new: bool,
    pub ciphertext: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DecryptResult {
    pub passages: Vec<Passage>,
    pub num_images: usize,
    pub filename: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ImageInfo {
    pub digest: String,
    pub index: usize,
    pub data: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ClipboardImage {
    pub name: String,
    pub data: String,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ConfigUpdate {
    pub font_size: Option<f32>,
    pub theme: Option<String>,
    pub data_dir: Option<String>,
    pub sidebar_width: Option<f32>,
    pub passage_list_width: Option<f32>,
}

/// Reject path separators, NUL bytes, empty names and `..` traversal segments/substrings.
/// Callers pass the bare file stem without the `.safe` extension.
pub fn validate_filename(filename: &str) -> Result<(), Error> {
    if filename.trim().is_empty() {
        return Err(Error::InvalidFilename(
            "filename cannot be empty".to_string(),
        ));
    }
    if filename.contains('/')
        || filename.contains('\\')
        || filename.contains('\0')
        || filename.contains("..")
        || filename == "."
    {
        return Err(Error::InvalidFilename(filename.to_string()));
    }
    Ok(())
}

/// Pure-Rust editor/session state machine. Holds no Tauri handles, mutexes or event emitters;
/// callers mutate it via `&mut self` methods and decide when to refresh their own UI state.
///
/// Open flow compatible with the legacy UI:
/// - `open_file(filename)` reads `<data_dir>/<filename>.safe` without touching the session; a
///   zero-byte file returns `is_new = true, ciphertext = None`, otherwise `is_new = false` with ciphertext.
/// - `create_file(filename, password)` writes an encrypted empty `PlainText` file to disk.
/// - `decrypt_file(filename, ciphertext, password)` decrypts (reading from disk when
///   `ciphertext` is empty), creates the active `EditorSession`, or returns a decryption/MAC error.
///
/// Alternatively `open_and_decrypt` handles both empty-file and ciphertext files in one call.
pub struct AppCore {
    pub config: Config,
    pub current_session: Option<EditorSession>,
    config_path: PathBuf,
}

impl Default for AppCore {
    fn default() -> Self {
        Self::new()
    }
}

impl AppCore {
    pub fn new() -> Self {
        Self {
            config: load_or_create_config(),
            current_session: None,
            config_path: get_config_file_path(),
        }
    }

    pub fn with_config(config: Config) -> Self {
        Self {
            config,
            current_session: None,
            config_path: get_config_file_path(),
        }
    }

    pub fn with_config_path(config: Config, config_path: PathBuf) -> Self {
        Self {
            config,
            current_session: None,
            config_path,
        }
    }

    fn data_dir(&self) -> Result<PathBuf, Error> {
        ensure_data_dir(&self.config.data_dir).map_err(Error::Message)
    }

    fn safe_file_path(&self, filename: &str) -> Result<PathBuf, Error> {
        validate_filename(filename)?;
        let data_dir = self.data_dir()?;
        Ok(data_dir.join(format!("{}.safe", filename)))
    }

    pub fn list_files(&self) -> Result<Vec<String>, Error> {
        let data_dir = self.data_dir()?;
        let mut files: Vec<String> = std::fs::read_dir(&data_dir)
            .map_err(|e| Error::Message(format!("Failed to read data directory: {}", e)))?
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let filename = entry.file_name().to_string_lossy().to_string();
                if filename.ends_with(".safe") {
                    Some(filename[..filename.len() - 5].to_string())
                } else {
                    None
                }
            })
            .collect();
        files.sort();
        Ok(files)
    }

    pub fn refresh_files(&self) -> Result<Vec<String>, Error> {
        self.list_files()
    }

    pub fn create_file(&self, filename: &str, password: &str) -> Result<(), Error> {
        self.create_file_with_mode(filename, password, FileMode::Article)
    }

    pub fn create_file_with_mode(
        &self,
        filename: &str,
        password: &str,
        mode: FileMode,
    ) -> Result<(), Error> {
        let file_path = self.safe_file_path(filename)?;
        if file_path.exists() {
            return Err(Error::FileAlreadyExists(filename.to_string()));
        }
        let plaintext = match mode {
            FileMode::Article => PlainText::empty(),
            FileMode::Chat => PlainText::new_chat(0, Vec::new()),
        };
        let ciphertext = plaintext.encrypt(password);
        std::fs::write(&file_path, ciphertext)
            .map_err(|e| Error::Message(format!("Failed to create file: {}", e)))
    }

    pub fn open_file(&self, filename: &str) -> Result<OpenFileResult, Error> {
        let file_path = self.safe_file_path(filename)?;
        if !file_path.exists() {
            return Err(Error::FileNotFound(filename.to_string()));
        }
        let content = std::fs::read_to_string(&file_path)
            .map_err(|e| Error::Message(format!("Failed to read file: {}", e)))?;

        if content.is_empty() {
            Ok(OpenFileResult {
                filename: filename.to_string(),
                is_new: true,
                ciphertext: None,
            })
        } else {
            Ok(OpenFileResult {
                filename: filename.to_string(),
                is_new: false,
                ciphertext: Some(content),
            })
        }
    }

    pub fn decrypt_file(
        &mut self,
        filename: &str,
        ciphertext: &str,
        password: &str,
    ) -> Result<DecryptResult, Error> {
        validate_filename(filename)?;
        let actual_ciphertext = if ciphertext.is_empty() {
            let file_path = self.safe_file_path(filename)?;
            if !file_path.exists() {
                return Err(Error::FileNotFound(filename.to_string()));
            }
            std::fs::read_to_string(&file_path)
                .map_err(|e| Error::Message(format!("Failed to read file: {}", e)))?
        } else {
            ciphertext.to_string()
        };

        let plaintext = PlainText::decrypt(password, &actual_ciphertext)?;
        let session = EditorSession::new(
            filename.to_string(),
            plaintext.clone(),
            password.to_string(),
        );
        self.current_session = Some(session);

        Ok(DecryptResult {
            passages: plaintext.passages().clone(),
            num_images: plaintext.num_images(),
            filename: filename.to_string(),
        })
    }

    /// Open `<filename>.safe` and start a session: non-empty files are decrypted with
    /// `password` (returning `MacFail`/`DecryptionFail` on wrong password); a zero-byte
    /// file is opened as an empty `PlainText` session marked dirty so the first save writes ciphertext.
    pub fn open_and_decrypt(
        &mut self,
        filename: &str,
        password: &str,
    ) -> Result<DecryptResult, Error> {
        let opened = self.open_file(filename)?;
        if opened.is_new {
            let plaintext = PlainText::empty();
            let mut session = EditorSession::new(
                filename.to_string(),
                plaintext.clone(),
                password.to_string(),
            );
            session.dirty = true;
            self.current_session = Some(session);
            Ok(DecryptResult {
                passages: plaintext.passages().clone(),
                num_images: plaintext.num_images(),
                filename: filename.to_string(),
            })
        } else {
            let ciphertext = opened.ciphertext.unwrap_or_default();
            self.decrypt_file(filename, &ciphertext, password)
        }
    }

    pub fn delete_file(&self, filename: &str) -> Result<(), Error> {
        let file_path = self.safe_file_path(filename)?;
        if !file_path.exists() {
            return Err(Error::FileNotFound(filename.to_string()));
        }
        std::fs::remove_file(&file_path)
            .map_err(|e| Error::Message(format!("Failed to delete file: {}", e)))
    }

    pub fn encrypt_and_save(&mut self) -> Result<(), Error> {
        let filename = {
            let session = self.current_session.as_ref().ok_or(Error::NoFileOpen)?;
            session.filename.clone()
        };
        let file_path = self.safe_file_path(&filename)?;
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        let ciphertext = session.plaintext.encrypt(&session.password);
        std::fs::write(&file_path, ciphertext)
            .map_err(|e| Error::Message(format!("Failed to save file: {}", e)))?;
        session.dirty = false;
        Ok(())
    }

    pub fn change_password(&mut self, old_password: &str, new_password: &str) -> Result<(), Error> {
        let filename = {
            let session = self.current_session.as_ref().ok_or(Error::NoFileOpen)?;
            if session.password != old_password {
                return Err(Error::OldPasswordIncorrect);
            }
            session.filename.clone()
        };
        let file_path = self.safe_file_path(&filename)?;
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        session.password = new_password.to_string();
        let ciphertext = session.plaintext.encrypt(&session.password);
        std::fs::write(&file_path, ciphertext)
            .map_err(|e| Error::Message(format!("Failed to save file: {}", e)))?;
        session.dirty = false;
        Ok(())
    }

    pub fn close_file(&mut self) -> Result<(), Error> {
        self.current_session = None;
        Ok(())
    }

    pub fn import_safe_notes(
        &mut self,
        file_path: &str,
        password: &str,
        new_filename: &str,
    ) -> Result<DecryptResult, Error> {
        let save_path = self.safe_file_path(new_filename)?;
        let path = PathBuf::from(file_path);
        let safe_note = load_safe_note_file(password, &path)?;
        let plaintext = safe_note.into_plaintext();
        let ciphertext = plaintext.encrypt(password);
        if save_path.exists() {
            return Err(Error::FileAlreadyExists(new_filename.to_string()));
        }
        std::fs::write(&save_path, ciphertext)
            .map_err(|e| Error::Message(format!("Failed to save imported file: {}", e)))?;

        let session = EditorSession::new(
            new_filename.to_string(),
            plaintext.clone(),
            password.to_string(),
        );
        self.current_session = Some(session);
        Ok(DecryptResult {
            passages: plaintext.passages().clone(),
            num_images: plaintext.num_images(),
            filename: new_filename.to_string(),
        })
    }

    pub fn get_file_mode(&self) -> FileMode {
        self.current_session
            .as_ref()
            .map(|s| s.plaintext.mode)
            .unwrap_or(FileMode::Article)
    }

    pub fn get_chat_messages(&self) -> Result<Vec<ChatMessage>, Error> {
        let session = self.current_session.as_ref().ok_or(Error::NoFileOpen)?;
        Ok(session.plaintext.chat_messages.clone())
    }

    pub fn add_chat_message(&mut self, content: impl Into<String>) -> Result<ChatMessage, Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        if session.plaintext.mode != FileMode::Chat {
            return Err(Error::Message("Not a chat file".to_string()));
        }
        let content = content.into();
        if content.trim().is_empty() {
            return Err(Error::Message("Message cannot be empty".to_string()));
        }
        let id = session.plaintext.next_id;
        session.plaintext.next_id += 1;
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let msg = ChatMessage {
            id,
            timestamp,
            content,
        };
        session.plaintext.chat_messages.push(msg.clone());
        session.dirty = true;
        Ok(msg)
    }

    pub fn update_chat_message(
        &mut self,
        message_id: usize,
        new_content: impl Into<String>,
    ) -> Result<(), Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        if session.plaintext.mode != FileMode::Chat {
            return Err(Error::Message("Not a chat file".to_string()));
        }
        let content = new_content.into();
        if content.trim().is_empty() {
            return Err(Error::Message("Message cannot be empty".to_string()));
        }
        let msg = session
            .plaintext
            .chat_messages
            .iter_mut()
            .find(|m| m.id == message_id)
            .ok_or_else(|| Error::Message(format!("Message {} not found", message_id)))?;
        msg.content = content;
        session.dirty = true;
        Ok(())
    }

    pub fn delete_chat_message(&mut self, message_id: usize) -> Result<(), Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        if session.plaintext.mode != FileMode::Chat {
            return Err(Error::Message("Not a chat file".to_string()));
        }
        let pos = session
            .plaintext
            .chat_messages
            .iter()
            .position(|m| m.id == message_id)
            .ok_or_else(|| Error::Message(format!("Message {} not found", message_id)))?;
        session.plaintext.chat_messages.remove(pos);
        session.dirty = true;
        Ok(())
    }

    pub fn get_passages(&self) -> Result<Vec<Passage>, Error> {
        let session = self.current_session.as_ref().ok_or(Error::NoFileOpen)?;
        Ok(session.plaintext.passages().clone())
    }

    pub fn update_passage_content(
        &mut self,
        index: usize,
        content: impl Into<String>,
    ) -> Result<(), Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        if index >= session.plaintext.num_passages() {
            return Err(Error::Message(format!(
                "Passage index {} out of bounds",
                index
            )));
        }
        session.plaintext.set_content(index, content.into());
        session.dirty = true;
        Ok(())
    }

    pub fn update_passage_title(
        &mut self,
        index: usize,
        title: impl Into<String>,
    ) -> Result<(), Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        if index >= session.plaintext.num_passages() {
            return Err(Error::Message(format!(
                "Passage index {} out of bounds",
                index
            )));
        }
        session.plaintext.set_title(index, title.into());
        session.dirty = true;
        Ok(())
    }

    pub fn add_passage(&mut self, title: impl Into<String>) -> Result<usize, Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        let index = if session.plaintext.num_passages() == 0 {
            0
        } else {
            session.current_passage_index + 1
        };
        session.plaintext.insert_new_passage(index, title.into());
        session.dirty = true;
        Ok(index)
    }

    pub fn remove_passage(&mut self, index: usize) -> Result<(), Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        if index >= session.plaintext.num_passages() {
            return Err(Error::Message(format!(
                "Passage index {} out of bounds",
                index
            )));
        }
        session.plaintext.remove_passage(index);
        session.dirty = true;
        if session.plaintext.num_passages() == 0 {
            session.current_passage_index = 0;
        } else if index < session.current_passage_index {
            session.current_passage_index -= 1;
        } else if session.current_passage_index >= session.plaintext.num_passages() {
            session.current_passage_index = session
                .plaintext
                .bounded_index(session.current_passage_index);
        }
        Ok(())
    }

    pub fn move_passage(&mut self, from: usize, to: usize) -> Result<(), Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        let num = session.plaintext.num_passages();
        if num == 0 {
            return Err(Error::Message("Passage index out of bounds".to_string()));
        }
        if from == to || (to == num && from + 1 == num) {
            return Ok(());
        }
        if from >= num || to > num {
            return Err(Error::Message("Passage index out of bounds".to_string()));
        }

        let passage = session.plaintext.remove_passage(from);
        let insert_index = if to == num {
            num - 1
        } else if from < to {
            to - 1
        } else {
            to
        };
        session.plaintext.content.insert(insert_index, passage);
        session.dirty = true;

        if session.current_passage_index == from {
            session.current_passage_index = insert_index;
        } else if from < session.current_passage_index
            && session.current_passage_index <= to.min(num - 1)
        {
            session.current_passage_index -= 1;
        } else if to <= session.current_passage_index && session.current_passage_index < from {
            session.current_passage_index += 1;
        }
        Ok(())
    }

    /// Insert copies of the selected passages from `source` right after the current
    /// passage in the open article session, in source-file order (indices are sorted
    /// and deduplicated). Copies image bytes only when referenced by imported content;
    /// digests are content-addressed so Markdown references stay valid. Leaves the
    /// current passage index and password unchanged and marks the session dirty.
    pub fn import_passages_after_current(
        &mut self,
        source: &PlainText,
        selected_indices: &[usize],
    ) -> Result<usize, Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        if session.plaintext.mode != FileMode::Article {
            return Err(Error::Message(
                "Only article files can import passages".to_string(),
            ));
        }
        if source.mode != FileMode::Article {
            return Err(Error::Message(
                "Source file is not an article file".to_string(),
            ));
        }
        let mut indices: Vec<usize> = selected_indices.to_vec();
        indices.sort_unstable();
        indices.dedup();
        if indices.is_empty() {
            return Ok(0);
        }
        let src_len = source.num_passages();
        if let Some(&bad) = indices.iter().find(|&&i| i >= src_len) {
            return Err(Error::Message(format!(
                "Source passage index {bad} out of bounds"
            )));
        }

        let num_before = session.plaintext.num_passages();
        let orig_idx = if num_before == 0 {
            0
        } else {
            session.current_passage_index.min(num_before - 1)
        };
        let insert_pos = if num_before == 0 { 0 } else { orig_idx + 1 };

        let mut imported_contents = Vec::with_capacity(indices.len());
        for (offset, &src_idx) in indices.iter().enumerate() {
            let src_p = source.passages()[src_idx].clone();
            let pos = insert_pos + offset;
            session.plaintext.insert_new_passage(pos, src_p.title);
            session.plaintext.set_content(pos, src_p.content.clone());
            imported_contents.push(src_p.content);
        }

        let src_digests: Vec<String> = source
            .images()
            .iter()
            .map(|bytes| sha256_hex(bytes))
            .collect();
        for (img_idx, img) in source.images().iter().enumerate() {
            let digest = &src_digests[img_idx];
            if session.image_digests.contains_key(digest) {
                continue;
            }
            if !imported_contents
                .iter()
                .any(|c| c.contains(digest.as_str()))
            {
                continue;
            }
            session.plaintext.images_mut().push(img.clone());
            let new_index = session.plaintext.num_images() - 1;
            session.image_digests.insert(digest.clone(), new_index);
        }

        session.dirty = true;
        let new_len = session.plaintext.num_passages();
        session.current_passage_index = orig_idx.min(new_len.saturating_sub(1));
        Ok(indices.len())
    }

    pub fn insert_image(&mut self, image_data: &[u8]) -> Result<String, Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        let digest = sha256_hex(image_data);
        if session.image_digests.contains_key(&digest) {
            return Ok(digest);
        }
        session.plaintext.images_mut().push(image_data.to_vec());
        let index = session.plaintext.num_images() - 1;
        session.image_digests.insert(digest.clone(), index);
        session.dirty = true;
        Ok(digest)
    }

    pub fn insert_image_base64(&mut self, image_data_b64: &str) -> Result<String, Error> {
        let image_data = base64_decode_to_bytes(image_data_b64)?;
        self.insert_image(&image_data)
    }

    pub fn get_images(&self) -> Result<Vec<ImageInfo>, Error> {
        let session = self.current_session.as_ref().ok_or(Error::NoFileOpen)?;
        let mut images: Vec<ImageInfo> = session
            .image_digests
            .iter()
            .map(|(digest, index)| {
                let data = session
                    .plaintext
                    .images()
                    .get(*index)
                    .map(crate::encode::base64_encode)
                    .unwrap_or_default();
                ImageInfo {
                    digest: digest.clone(),
                    index: *index,
                    data,
                }
            })
            .collect();
        images.sort_by_key(|info| info.index);
        Ok(images)
    }

    pub fn images(&self) -> Result<Vec<ImageInfo>, Error> {
        self.get_images()
    }

    pub fn image_bytes_by_digest(&self, digest: &str) -> Option<&[u8]> {
        let session = self.current_session.as_ref()?;
        let index = *session.image_digests.get(digest)?;
        session.plaintext.images().get(index).map(Vec::as_slice)
    }

    pub fn get_image_metadata(&self, index: usize) -> Result<String, Error> {
        let session = self.current_session.as_ref().ok_or(Error::NoFileOpen)?;
        if index >= session.plaintext.num_images() {
            return Err(Error::Message(format!(
                "Image index {} out of bounds",
                index
            )));
        }
        let image_data = &session.plaintext.images()[index];
        Ok(crate::png::read_png_metadata(image_data)
            .unwrap_or_else(|| "No PNG metadata found".to_string()))
    }

    pub fn delete_image(&mut self, digest: &str) -> Result<(), Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        let idx = session
            .image_digests
            .remove(digest)
            .ok_or_else(|| Error::Message(format!("Image digest {} not found", digest)))?;
        session.plaintext.images_mut().remove(idx);
        let shifted: Vec<(String, usize)> = session
            .image_digests
            .drain()
            .map(|(d, i)| (d, if i > idx { i - 1 } else { i }))
            .collect();
        for (d, i) in shifted {
            session.image_digests.insert(d, i);
        }
        session.dirty = true;
        Ok(())
    }

    pub fn find_referenced_digests(&self) -> Result<Vec<String>, Error> {
        let session = self.current_session.as_ref().ok_or(Error::NoFileOpen)?;
        let mut refs = HashSet::new();
        for passage in session.plaintext.passages() {
            let content = &passage.content;
            let mut pos = 0;
            while pos < content.len() {
                let Some(start) = content[pos..].find("![") else {
                    break;
                };
                let abs_start = pos + start;
                if let Some(close_alt) = content[abs_start..].find("](") {
                    let paren_start = abs_start + close_alt + 2;
                    if let Some(close_paren) = content[paren_start..].find(')') {
                        let digest = &content[paren_start..paren_start + close_paren];
                        if digest.len() == 64 && digest.chars().all(|c| c.is_ascii_hexdigit()) {
                            refs.insert(digest.to_lowercase());
                        }
                        pos = paren_start + close_paren + 1;
                        continue;
                    }
                }
                pos = abs_start + 2;
            }
        }
        let mut sorted: Vec<String> = refs.into_iter().collect();
        sorted.sort();
        Ok(sorted)
    }

    pub fn get_current_file(&self) -> Result<String, Error> {
        let session = self.current_session.as_ref().ok_or(Error::NoFileOpen)?;
        Ok(session.filename.clone())
    }

    pub fn set_current_passage(&mut self, index: usize) -> Result<(), Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        if index >= session.plaintext.num_passages() {
            return Err(Error::Message(format!(
                "Passage index {} out of bounds",
                index
            )));
        }
        session.current_passage_index = index;
        Ok(())
    }

    pub fn get_current_passage_index(&self) -> Result<usize, Error> {
        let session = self.current_session.as_ref().ok_or(Error::NoFileOpen)?;
        Ok(session.current_passage_index)
    }

    pub fn is_dirty(&self) -> Result<bool, Error> {
        let session = self.current_session.as_ref().ok_or(Error::NoFileOpen)?;
        Ok(session.dirty)
    }

    /// Append passages and unique images from another `.safe` file without duplicating
    /// image entries that are already present (by SHA-256 digest).
    pub fn append_file(&mut self, filename: &str, password: &str) -> Result<(), Error> {
        validate_filename(filename)?;
        {
            let session = self.current_session.as_ref().ok_or(Error::NoFileOpen)?;
            if session.filename == filename {
                return Err(Error::Message("Cannot append to self".to_string()));
            }
        }

        let file_path = self.safe_file_path(filename)?;
        if !file_path.exists() {
            return Err(Error::FileNotFound(filename.to_string()));
        }
        let content = std::fs::read_to_string(&file_path)
            .map_err(|e| Error::Message(format!("Failed to read file: {}", e)))?;
        if content.is_empty() {
            return Err(Error::Message(format!("File '{}' is empty", filename)));
        }
        let other_plaintext = PlainText::decrypt(password, &content)?;

        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        session
            .plaintext
            .content
            .extend(other_plaintext.content.iter().cloned());
        for image in other_plaintext.images() {
            let digest = sha256_hex(image);
            if !session.image_digests.contains_key(&digest) {
                session.plaintext.images_mut().push(image.clone());
                let new_idx = session.plaintext.num_images() - 1;
                session.image_digests.insert(digest, new_idx);
            }
        }
        session.dirty = true;
        Ok(())
    }

    pub fn get_config(&self) -> Config {
        self.config.clone()
    }

    pub fn get_data_dir(&self) -> String {
        self.config.data_dir.clone()
    }

    pub fn update_config(&mut self, update: ConfigUpdate) -> Result<Config, Error> {
        self.update_config_fields(
            update.font_size,
            update.theme,
            update.data_dir,
            update.sidebar_width,
            update.passage_list_width,
        )
    }

    pub fn update_config_fields(
        &mut self,
        font_size: Option<f32>,
        theme: Option<String>,
        data_dir: Option<String>,
        sidebar_width: Option<f32>,
        passage_list_width: Option<f32>,
    ) -> Result<Config, Error> {
        if let Some(size) = font_size {
            self.config.font_size = size;
        }
        if let Some(t) = theme {
            self.config.theme = t;
        }
        if let Some(dir) = data_dir {
            ensure_data_dir(&dir).map_err(Error::Message)?;
            self.config.data_dir = dir;
        }
        if let Some(w) = sidebar_width {
            self.config.sidebar_width = w;
        }
        if let Some(w) = passage_list_width {
            self.config.passage_list_width = w;
        }

        if let Some(parent) = self.config_path.parent() {
            std::fs::create_dir_all(parent).map_err(Error::from)?;
        }
        save_config_to_path(&self.config_path, &self.config)?;
        Ok(self.config.clone())
    }

    pub fn read_image_files(uris: &[String]) -> Result<Vec<ClipboardImage>, Error> {
        let mut images = Vec::new();
        for line in uris {
            let path = if let Some(p) = line.strip_prefix("file://") {
                p.to_string()
            } else if line.starts_with('/') {
                line.clone()
            } else {
                continue;
            };
            let name = std::path::Path::new(&path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("image.png")
                .to_string();
            if let Ok(data) = std::fs::read(&path) {
                let b64 = crate::encode::base64_encode(&data);
                images.push(ClipboardImage { name, data: b64 });
            }
        }
        if images.is_empty() {
            Err(Error::Message("No image files found".to_string()))
        } else {
            Ok(images)
        }
    }
}

fn save_config_to_path(path: &std::path::Path, config: &Config) -> Result<(), Error> {
    let content = toml::to_string(config)
        .map_err(|e| Error::Message(format!("Failed to serialize config: {}", e)))?;
    std::fs::write(path, content)
        .map_err(|e| Error::Message(format!("Failed to save config: {}", e)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_structures::{IMAGE_SEP, Passage};
    use crate::encode::base64_encode;

    fn make_core(dir: &tempfile::TempDir) -> AppCore {
        let data_dir = dir.path().join("data");
        let config = Config {
            data_dir: data_dir.to_string_lossy().to_string(),
            ..Config::default()
        };
        AppCore::with_config_path(config, dir.path().join("config.toml"))
    }

    fn open_session_with_passages(core: &mut AppCore) {
        let pt = PlainText::from_passages(vec![
            Passage::new(0, "Title 1".to_string(), "Content 1".to_string()),
            Passage::new(1, "Title 2".to_string(), "Content 2".to_string()),
        ]);
        core.current_session = Some(EditorSession::new(
            "test".to_string(),
            pt,
            "password".to_string(),
        ));
    }

    fn encrypt_raw_legacy(password: &str, raw: &[u8]) -> String {
        use aes::cipher::{BlockEncryptMut, KeyIvInit, block_padding::Pkcs7};
        use hmac::{Hmac, Mac};
        use rand::{RngCore, SeedableRng};

        let key = crate::cipher::key_derive(password);
        let mut iv = [0u8; 16];
        rand::rngs::StdRng::from_os_rng().fill_bytes(&mut iv);
        let encrypted = cbc::Encryptor::<aes::Aes128>::new(&key.into(), &iv.into())
            .encrypt_padded_vec_mut::<Pkcs7>(raw);
        let mut mac = Hmac::<sha2::Sha256>::new_from_slice(&key).unwrap();
        mac.update(&encrypted);
        format!(
            "{}\n{}\n{}",
            base64_encode(iv),
            base64_encode(&encrypted),
            base64_encode(mac.finalize().into_bytes())
        )
    }

    #[test]
    fn test_filename_traversal_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = make_core(&dir);
        let bad_names = [
            "../evil", "..\\evil", "a/b", "a\\b", "..", ".", "foo..bar", "foo\0bar", "", "   ",
        ];
        for name in bad_names {
            assert!(
                core.create_file(name, "pw").is_err(),
                "create should reject {:?}",
                name
            );
            assert!(
                core.open_file(name).is_err(),
                "open should reject {:?}",
                name
            );
            assert!(
                core.delete_file(name).is_err(),
                "delete should reject {:?}",
                name
            );
            assert!(
                core.decrypt_file(name, "abc", "pw").is_err(),
                "decrypt should reject {:?}",
                name
            );
        }
        assert!(!dir.path().join("evil.safe").exists());
        assert!(core.create_file("正常-章节_1", "pw").is_ok());
        assert!(
            core.list_files()
                .unwrap()
                .contains(&"正常-章节_1".to_string())
        );
    }

    #[test]
    fn test_file_crud_and_open_decrypt_flow() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = make_core(&dir);
        assert!(core.list_files().unwrap().is_empty());

        core.create_file("novel", "pass1").unwrap();
        assert!(matches!(
            core.create_file("novel", "pass1"),
            Err(Error::FileAlreadyExists(_))
        ));

        let opened = core.open_file("novel").unwrap();
        assert!(!opened.is_new);
        assert!(opened.ciphertext.is_some());
        assert!(core.current_session.is_none());

        assert!(
            core.decrypt_file("novel", opened.ciphertext.as_deref().unwrap(), "wrong")
                .is_err()
        );
        let dec = core
            .decrypt_file("novel", opened.ciphertext.as_deref().unwrap(), "pass1")
            .unwrap();
        assert_eq!(dec.filename, "novel");
        assert_eq!(core.get_current_file().unwrap(), "novel");

        core.close_file().unwrap();
        assert!(core.current_session.is_none());
        assert!(core.get_passages().is_err());

        core.delete_file("novel").unwrap();
        assert!(matches!(
            core.open_file("novel"),
            Err(Error::FileNotFound(_))
        ));

        let data_dir = core.data_dir().unwrap();
        std::fs::write(data_dir.join("empty.safe"), "").unwrap();
        let opened_empty = core.open_file("empty").unwrap();
        assert!(opened_empty.is_new);
        assert!(opened_empty.ciphertext.is_none());
        let res = core.open_and_decrypt("empty", "pw").unwrap();
        assert!(res.passages.is_empty());
        assert!(core.is_dirty().unwrap());
    }

    #[test]
    fn test_save_and_change_password_and_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = make_core(&dir);
        core.create_file("doc", "old_pass").unwrap();
        core.decrypt_file("doc", "", "old_pass").unwrap();

        core.add_passage("章节一").unwrap();
        let idx = core.get_passages().unwrap().len() - 1;
        core.update_passage_content(idx, "正文内容").unwrap();
        assert!(core.is_dirty().unwrap());

        core.encrypt_and_save().unwrap();
        assert!(!core.is_dirty().unwrap());

        assert!(matches!(
            core.change_password("bad_old", "new_pass"),
            Err(Error::OldPasswordIncorrect)
        ));
        core.change_password("old_pass", "new_pass").unwrap();
        core.close_file().unwrap();

        assert!(core.decrypt_file("doc", "", "old_pass").is_err());
        let reopened = core.decrypt_file("doc", "", "new_pass").unwrap();
        assert_eq!(reopened.passages.len(), 1);
        assert!(reopened.passages.iter().any(|p| p.content == "正文内容"));
    }

    #[test]
    fn test_editor_passage_crud_move_and_index_adjustment() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = make_core(&dir);
        open_session_with_passages(&mut core);

        core.update_passage_content(0, "New Content".to_string())
            .unwrap();
        assert_eq!(core.get_passages().unwrap()[0].content, "New Content");

        let added = core.add_passage("New Title".to_string()).unwrap();
        assert_eq!(added, 1);
        assert_eq!(core.get_passages().unwrap()[1].title, "New Title");

        core.move_passage(0, 2).unwrap();
        assert_eq!(core.get_passages().unwrap()[0].title, "New Title");

        core.set_current_passage(2).unwrap();
        core.remove_passage(0).unwrap();
        assert_eq!(core.get_passages().unwrap().len(), 2);
        assert_eq!(core.get_current_passage_index().unwrap(), 1);

        core.set_current_passage(0).unwrap();
        core.remove_passage(1).unwrap();
        assert_eq!(core.get_current_passage_index().unwrap(), 0);

        assert!(core.set_current_passage(99).is_err());
        assert!(core.move_passage(0, 999).is_err());
    }

    #[test]
    fn test_images_dedup_delete_and_references() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = make_core(&dir);
        open_session_with_passages(&mut core);

        let d1 = core.insert_image(&[1, 2, 3]).unwrap();
        let d2 = core.insert_image_base64(&base64_encode([4, 5, 6])).unwrap();
        let d1_again = core.insert_image(&[1, 2, 3]).unwrap();
        assert_eq!(d1, d1_again);
        assert_eq!(core.get_images().unwrap().len(), 2);
        assert_eq!(core.images().unwrap().len(), 2);
        assert_eq!(
            core.image_bytes_by_digest(&d1),
            Some([1u8, 2, 3].as_slice())
        );

        core.update_passage_content(0, format!("![alt]({})", d1.to_uppercase()))
            .unwrap();
        let refs = core.find_referenced_digests().unwrap();
        assert_eq!(refs, vec![d1.clone()]);

        core.delete_image(&d2).unwrap();
        let imgs = core.get_images().unwrap();
        assert_eq!(imgs.len(), 1);
        assert_eq!(imgs[0].index, 0);
        assert!(core.delete_image(&d2).is_err());
    }

    #[test]
    fn test_append_file_no_duplicate_images() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = make_core(&dir);

        let mut pt_a = PlainText::from_passages(vec![
            Passage::new(0, "A".to_string(), "a".to_string()),
            Passage::new(1, ".ai".to_string(), "legacy ordinary".to_string()),
        ]);
        pt_a.images.push(vec![1, 2, 3]);
        std::fs::write(
            core.data_dir().unwrap().join("file_a.safe"),
            pt_a.encrypt("pw"),
        )
        .unwrap();

        let mut pt_b =
            PlainText::from_passages(vec![Passage::new(0, "B".to_string(), "b".to_string())]);
        pt_b.images.push(vec![1, 2, 3]);
        pt_b.images.push(vec![4, 5, 6]);
        std::fs::write(
            core.data_dir().unwrap().join("file_b.safe"),
            pt_b.encrypt("pw"),
        )
        .unwrap();

        core.decrypt_file("file_a", "", "pw").unwrap();
        core.append_file("file_b", "pw").unwrap();

        assert_eq!(
            core.current_session
                .as_ref()
                .unwrap()
                .plaintext
                .num_images(),
            2
        );
        assert_eq!(core.get_passages().unwrap().len(), 3);
        assert_eq!(core.get_images().unwrap().len(), 2);
        assert!(core.append_file("file_a", "pw").is_err());
    }

    #[test]
    fn test_update_config_persists_to_given_path() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = make_core(&dir);
        let new_data_dir = dir.path().join("new_data");
        let cfg = core
            .update_config(ConfigUpdate {
                font_size: Some(20.0),
                theme: Some("light".to_string()),
                data_dir: Some(new_data_dir.to_string_lossy().to_string()),
                ..ConfigUpdate::default()
            })
            .unwrap();
        assert_eq!(cfg.font_size, 20.0);
        assert_eq!(cfg.theme, "light");

        let cfg2 = core
            .update_config_fields(None, None, None, Some(250.0), Some(180.0))
            .unwrap();
        assert_eq!(cfg2.sidebar_width, 250.0);
        assert_eq!(cfg2.passage_list_width, 180.0);

        let saved = std::fs::read_to_string(dir.path().join("config.toml")).unwrap();
        let parsed: Config = toml::from_str(&saved).unwrap();
        assert_eq!(parsed.font_size, 20.0);
        assert_eq!(parsed.theme, "light");
        assert_eq!(parsed.sidebar_width, 250.0);
        assert_eq!(parsed.passage_list_width, 180.0);
    }

    #[test]
    fn test_ciphertext_three_line_format_and_images_roundtrip() {
        let mut pt = PlainText::from_passages(vec![Passage::new(
            0,
            "标题".to_string(),
            "正文".to_string(),
        )]);
        pt.images.push(vec![0x88, 1, 2]);
        let enc = pt.encrypt("pw");
        let lines: Vec<&str> = enc.split('\n').collect();
        assert_eq!(lines.len(), 3);

        let dec = PlainText::decrypt("pw", &enc).unwrap();
        assert_eq!(dec.images()[0], vec![0x88, 1, 2]);

        let raw = pt.encode();
        let sep_pos = raw.iter().position(|&b| b == IMAGE_SEP).unwrap();
        assert_eq!(raw[sep_pos + 1..sep_pos + 5], 1u32.to_le_bytes());
    }

    #[test]
    fn test_legacy_workspace_session_file_decrypt_and_resave_clean() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = make_core(&dir);
        core.data_dir().unwrap();

        let title1 = base64_encode("章节一");
        let body1 = base64_encode("正文一");
        let title2 = base64_encode(".ai");
        let body2 = base64_encode("legacy ai passage body");
        let passages = format!("{}-{}|{}-{}", title1, body1, title2, body2);

        let raw_images = {
            let mut v = vec![IMAGE_SEP];
            v.extend_from_slice(&2u32.to_le_bytes());
            for img in [b"img-one".as_slice(), b"\x88img-two".as_slice()] {
                v.extend_from_slice(&(img.len() as u32).to_le_bytes());
                v.extend_from_slice(img);
            }
            v
        };

        for (suffix, tail_extra) in [
            (
                format!(
                    ":WORKSPACE{}:SESSION{}:FontSize=24",
                    base64_encode("{\"characters\":[corrupt"),
                    base64_encode("[{\"role\":\"user\"}]")
                ),
                true,
            ),
            (
                ":WORKSPACE!!!invalid-base64@@@:SESSIONnot-json:FontSize=24".to_string(),
                true,
            ),
        ] {
            let mut raw = passages.clone().into_bytes();
            raw.extend_from_slice(suffix.as_bytes());
            if tail_extra {
                raw.extend_from_slice(&raw_images);
            }
            let ciphertext = encrypt_raw_legacy("pw", &raw);
            std::fs::write(core.data_dir().unwrap().join("legacy.safe"), ciphertext).unwrap();

            let res = core.open_and_decrypt("legacy", "pw").unwrap();
            assert_eq!(res.passages.len(), 2);
            assert_eq!(res.passages[0].title, "章节一");
            assert_eq!(res.passages[0].content, "正文一");
            assert_eq!(res.passages[1].title, ".ai");
            assert_eq!(res.passages[1].content, "legacy ai passage body");
            assert_eq!(res.num_images, 2);

            core.encrypt_and_save().unwrap();
            let saved =
                std::fs::read_to_string(core.data_dir().unwrap().join("legacy.safe")).unwrap();
            let decoded = PlainText::decrypt("pw", &saved).unwrap();
            let reencoded = decoded.encode();
            let text_end = reencoded
                .iter()
                .position(|&b| b == IMAGE_SEP)
                .unwrap_or(reencoded.len());
            let encoded_str = String::from_utf8(reencoded[..text_end].to_vec()).unwrap();
            assert!(!encoded_str.contains(":WORKSPACE"));
            assert!(!encoded_str.contains(":SESSION"));
            assert!(encoded_str.contains(":FontSize=24"));

            core.close_file().unwrap();
            let res2 = core.open_and_decrypt("legacy", "pw").unwrap();
            assert_eq!(res2.passages.len(), 2);
            assert_eq!(res2.num_images, 2);
            let session = core.current_session.as_ref().unwrap();
            assert_eq!(session.plaintext.images()[0], b"img-one".to_vec());
            assert_eq!(session.plaintext.images()[1], b"\x88img-two".to_vec());

            core.update_passage_title(1, "renamed ai").unwrap();
            core.remove_passage(1).unwrap();
            assert_eq!(core.get_passages().unwrap().len(), 1);
            assert_eq!(core.get_passages().unwrap()[0].title, "章节一");
            core.close_file().unwrap();
        }
    }

    #[test]
    fn test_legacy_passages_only_formats_decrypt() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = make_core(&dir);
        core.data_dir().unwrap();

        let passages = format!(
            "{}-{}",
            base64_encode("Old"),
            base64_encode("Pre-workspace content")
        );
        for text in [
            format!("{}:FontSize=24", passages),
            passages.clone(),
            format!("{}:SESSION{}:FontSize=24", passages, base64_encode("[]")),
        ] {
            let raw_ciphertext = encrypt_raw_legacy("pw", text.as_bytes());
            std::fs::write(core.data_dir().unwrap().join("old.safe"), raw_ciphertext).unwrap();
            let res = core.open_and_decrypt("old", "pw").unwrap();
            assert_eq!(res.passages.len(), 1);
            assert_eq!(res.passages[0].title, "Old");
            assert_eq!(res.passages[0].content, "Pre-workspace content");
            core.close_file().unwrap();
        }
    }
}
