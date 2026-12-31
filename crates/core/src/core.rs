use std::collections::HashSet;
use std::path::PathBuf;

use crate::agent::executor::{ToolResult, execute_tool};
use crate::agent::parser::{ParsedToolCall, parse_tool_calls, to_session_tool_calls};
use crate::agent::session::{Session, SessionMessage, ToolCall, ToolCallStatus};
use crate::agent::skills::{Skill, get_all_skills, get_builtin_skills};
use crate::agent::tools::{ToolDefinition, get_tool_definitions, requires_confirmation};
use crate::agent::workspace::{Character, KeyValueEntry, Relationship, Workspace};
use crate::config::{Config, ensure_data_dir, get_config_file_path, load_or_create_config};
use crate::copilot::{AI_PASSAGE_NAME, CopilotSettings};
use crate::data_structures::{Passage, PlainText};
use crate::encode::base64_decode_to_bytes;
use crate::error::Error;
use crate::llm::{build_agent_messages, build_copilot_messages};
use crate::safe_note::load_safe_note_file;
use crate::state::{AppStateResponse, EditorSession, sha256_hex};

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

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ConfigUpdate {
    pub font_size: Option<f32>,
    pub theme: Option<String>,
    pub llamacpp_url: Option<String>,
    pub data_dir: Option<String>,
    pub sidebar_width: Option<f32>,
    pub passage_list_width: Option<f32>,
    pub copilot_width: Option<f32>,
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

fn is_read_only_tool(tool_name: &str) -> bool {
    matches!(
        tool_name,
        "read_passage"
            | "list_passages"
            | "list_characters"
            | "get_character"
            | "list_relationships"
            | "query_character_relationships"
            | "get_kv"
            | "list_kv"
            | "get_ai_settings"
    )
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

    pub fn get_state(&self) -> AppStateResponse {
        AppStateResponse::from_session(self.current_session.as_ref())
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
        let file_path = self.safe_file_path(filename)?;
        if file_path.exists() {
            return Err(Error::FileAlreadyExists(filename.to_string()));
        }
        let plaintext = PlainText::empty();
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
        session.sync_copilot_to_ai_passage();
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
        session.sync_copilot_to_ai_passage();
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
        if session.plaintext.title_of_passage(index).as_deref() == Some(AI_PASSAGE_NAME) {
            return Err(Error::Message(
                "Cannot rename the AI settings passage".to_string(),
            ));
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
        if session.plaintext.title_of_passage(index).as_deref() == Some(AI_PASSAGE_NAME) {
            return Err(Error::Message(
                "Cannot delete the AI settings passage".to_string(),
            ));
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
            update.llamacpp_url,
            update.data_dir,
            update.sidebar_width,
            update.passage_list_width,
            update.copilot_width,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_config_fields(
        &mut self,
        font_size: Option<f32>,
        theme: Option<String>,
        llamacpp_url: Option<String>,
        data_dir: Option<String>,
        sidebar_width: Option<f32>,
        passage_list_width: Option<f32>,
        copilot_width: Option<f32>,
    ) -> Result<Config, Error> {
        if let Some(size) = font_size {
            self.config.font_size = size;
        }
        if let Some(t) = theme {
            self.config.theme = t;
        }
        if let Some(url) = llamacpp_url {
            self.config.llamacpp_url = url;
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
        if let Some(w) = copilot_width {
            self.config.copilot_width = w;
        }

        if let Some(parent) = self.config_path.parent() {
            std::fs::create_dir_all(parent).map_err(Error::from)?;
        }
        save_config_to_path(&self.config_path, &self.config)?;
        Ok(self.config.clone())
    }

    pub fn load_ai_settings(&self) -> Result<CopilotSettings, Error> {
        let session = self.current_session.as_ref().ok_or(Error::NoFileOpen)?;
        Ok(session.copilot_settings.clone())
    }

    pub fn update_copilot_settings(&mut self, settings: CopilotSettings) -> Result<(), Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        session.copilot_settings = settings;
        session.dirty = true;
        Ok(())
    }

    pub fn save_ai_settings(&mut self, settings: CopilotSettings) -> Result<(), Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        session.copilot_settings = settings;
        session.sync_copilot_to_ai_passage();
        session.dirty = true;
        Ok(())
    }

    pub fn clear_copilot(&self) -> CopilotSettings {
        CopilotSettings::default()
    }

    pub fn reset_copilot_settings(&mut self) -> Result<CopilotSettings, Error> {
        match self.current_session.as_mut() {
            Some(session) => {
                session.copilot_settings.reset_to_default();
                session.dirty = true;
                Ok(session.copilot_settings.clone())
            }
            None => Ok(CopilotSettings::default()),
        }
    }

    pub fn get_workspace(&self) -> Result<Workspace, Error> {
        let session = self.current_session.as_ref().ok_or(Error::NoFileOpen)?;
        Ok(session.plaintext.workspace.clone())
    }

    pub fn get_characters(&self) -> Result<Vec<Character>, Error> {
        let session = self.current_session.as_ref().ok_or(Error::NoFileOpen)?;
        Ok(session.plaintext.workspace.characters.clone())
    }

    pub fn add_character(
        &mut self,
        name: impl Into<String>,
        description: impl Into<String>,
    ) -> Result<Character, Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        let character = session
            .plaintext
            .workspace
            .add_character(name.into(), description.into());
        session.dirty = true;
        Ok(character)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_character(
        &mut self,
        character_id: usize,
        name: Option<String>,
        description: Option<String>,
        aliases: Option<Vec<String>>,
        traits: Option<Vec<String>>,
        notes: Option<String>,
    ) -> Result<Character, Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        let character = session
            .plaintext
            .workspace
            .update_character(character_id, name, description, aliases, traits, notes)
            .map_err(Error::Message)?;
        session.dirty = true;
        Ok(character)
    }

    pub fn remove_character(&mut self, character_id: usize) -> Result<Character, Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        let character = session
            .plaintext
            .workspace
            .remove_character(character_id)
            .map_err(Error::Message)?;
        session.dirty = true;
        Ok(character)
    }

    pub fn get_relationships(&self) -> Result<Vec<Relationship>, Error> {
        let session = self.current_session.as_ref().ok_or(Error::NoFileOpen)?;
        Ok(session.plaintext.workspace.relationships.clone())
    }

    pub fn add_relationship(
        &mut self,
        character_a_id: usize,
        character_b_id: usize,
        relationship_type: impl Into<String>,
        description: impl Into<String>,
    ) -> Result<Relationship, Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        let relationship = session
            .plaintext
            .workspace
            .add_relationship(
                character_a_id,
                character_b_id,
                relationship_type.into(),
                description.into(),
            )
            .map_err(Error::Message)?;
        session.dirty = true;
        Ok(relationship)
    }

    pub fn update_relationship(
        &mut self,
        relationship_id: usize,
        relationship_type: Option<String>,
        description: Option<String>,
    ) -> Result<Relationship, Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        let relationship = session
            .plaintext
            .workspace
            .update_relationship(relationship_id, relationship_type, description)
            .map_err(Error::Message)?;
        session.dirty = true;
        Ok(relationship)
    }

    pub fn remove_relationship(&mut self, relationship_id: usize) -> Result<Relationship, Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        let relationship = session
            .plaintext
            .workspace
            .remove_relationship(relationship_id)
            .map_err(Error::Message)?;
        session.dirty = true;
        Ok(relationship)
    }

    pub fn get_kv_store(&self) -> Result<Vec<KeyValueEntry>, Error> {
        let session = self.current_session.as_ref().ok_or(Error::NoFileOpen)?;
        Ok(session.plaintext.workspace.key_value_store.clone())
    }

    pub fn set_kv(
        &mut self,
        key: impl Into<String>,
        value: impl Into<String>,
        category: impl Into<String>,
        notes: impl Into<String>,
    ) -> Result<(), Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        session
            .plaintext
            .workspace
            .set_kv(key.into(), value.into(), category.into(), notes.into());
        session.dirty = true;
        Ok(())
    }

    pub fn delete_kv(&mut self, key: &str) -> Result<KeyValueEntry, Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        let entry = session
            .plaintext
            .workspace
            .delete_kv(key)
            .ok_or_else(|| Error::Message(format!("Key '{}' not found", key)))?;
        session.dirty = true;
        Ok(entry)
    }

    pub fn get_session(&self) -> Result<Session, Error> {
        let session = self.current_session.as_ref().ok_or(Error::NoFileOpen)?;
        Ok(session.plaintext.session.clone())
    }

    pub fn edit_session_message(
        &mut self,
        message_id: usize,
        new_content: impl Into<String>,
    ) -> Result<(), Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        session
            .plaintext
            .session
            .edit_message(message_id, new_content.into())
            .map_err(Error::Message)?;
        session.dirty = true;
        Ok(())
    }

    pub fn delete_session_message(&mut self, message_id: usize) -> Result<SessionMessage, Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        let message = session
            .plaintext
            .session
            .delete_message(message_id)
            .map_err(Error::Message)?;
        session.dirty = true;
        Ok(message)
    }

    pub fn compress_session(&mut self, summary: impl Into<String>) -> Result<(), Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        session.plaintext.session.compress(summary.into());
        session.dirty = true;
        Ok(())
    }

    pub fn clear_session(&mut self) -> Result<(), Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        session.plaintext.session.clear();
        session.dirty = true;
        Ok(())
    }

    pub fn get_tool_definitions(&self) -> Vec<ToolDefinition> {
        get_tool_definitions()
    }

    pub fn get_pending_tool_calls(&self) -> Result<Vec<ToolCall>, Error> {
        let session = self.current_session.as_ref().ok_or(Error::NoFileOpen)?;
        Ok(session
            .plaintext
            .session
            .get_pending_tool_calls()
            .into_iter()
            .cloned()
            .collect())
    }

    pub fn confirm_tool_call(&mut self, tool_call_id: &str, confirmed: bool) -> Result<(), Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        if confirmed {
            session
                .plaintext
                .session
                .confirm_tool_call(tool_call_id)
                .map_err(Error::Message)?;
        } else {
            session
                .plaintext
                .session
                .cancel_tool_call(tool_call_id)
                .map_err(Error::Message)?;
        }
        session.dirty = true;
        Ok(())
    }

    pub fn execute_tool(&mut self, tool_call: &ParsedToolCall) -> Result<ToolResult, Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        let result = execute_tool(
            tool_call,
            &mut session.plaintext,
            &mut session.copilot_settings,
        );
        if result.success && !is_read_only_tool(&tool_call.tool_name) {
            session.dirty = true;
        }
        Ok(result)
    }

    /// Execute a tool call in the active session after state-machine checks:
    /// auto-execute tools (`confirmation_required == false`) are created with `Confirmed`
    /// status and can run directly; confirmation-required tools must be `Confirmed` via
    /// `confirm_tool_call(id, true)` first. Cancelled or already-executed calls are rejected.
    pub fn execute_confirmed_tool(&mut self, tool_call_id: &str) -> Result<ToolResult, Error> {
        let tc = {
            let session = self.current_session.as_ref().ok_or(Error::NoFileOpen)?;
            session
                .plaintext
                .session
                .messages
                .iter()
                .filter_map(|m| m.tool_calls.as_ref())
                .flat_map(|tcs| tcs.iter())
                .find(|tc| tc.id == tool_call_id)
                .cloned()
                .ok_or_else(|| Error::Message(format!("Tool call {} not found", tool_call_id)))?
        };

        match tc.status {
            ToolCallStatus::Cancelled => {
                return Err(Error::Message(format!(
                    "Tool call {} is cancelled",
                    tool_call_id
                )));
            }
            ToolCallStatus::Executed => {
                return Err(Error::Message(format!(
                    "Tool call {} is already executed",
                    tool_call_id
                )));
            }
            ToolCallStatus::Pending if requires_confirmation(&tc.tool_name) => {
                return Err(Error::Message(format!(
                    "Tool call {} requires user confirmation before execution",
                    tool_call_id
                )));
            }
            _ => {}
        }

        let parsed = ParsedToolCall {
            id: tc.id.clone(),
            tool_name: tc.tool_name.clone(),
            arguments: tc.arguments.clone(),
        };

        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        let result = execute_tool(
            &parsed,
            &mut session.plaintext,
            &mut session.copilot_settings,
        );
        if result.success {
            session
                .plaintext
                .session
                .mark_tool_executed(tool_call_id)
                .map_err(Error::Message)?;
        } else {
            let _ = session.plaintext.session.mark_tool_failed(tool_call_id);
        }
        let tool_output = if result.success {
            result.output.clone()
        } else {
            format!(
                "ERROR: {}",
                result
                    .error
                    .clone()
                    .unwrap_or_else(|| result.output.clone())
            )
        };
        session
            .plaintext
            .session
            .add_tool_result(tool_call_id.to_string(), tool_output);
        session.dirty = true;
        Ok(result)
    }

    pub fn reject_tool_call(&mut self, tool_call_id: &str) -> Result<(), Error> {
        self.confirm_tool_call(tool_call_id, false)?;
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        session.plaintext.session.add_tool_result(
            tool_call_id.to_string(),
            "User rejected this tool call.".to_string(),
        );
        session.dirty = true;
        Ok(())
    }

    pub fn build_agent_continuation(
        &self,
        current_passage: &str,
    ) -> Result<Vec<serde_json::Value>, Error> {
        let session = self.current_session.as_ref().ok_or(Error::NoFileOpen)?;
        Ok(build_agent_messages(
            &session.plaintext.workspace,
            &session.copilot_settings,
            &session.plaintext.session.messages,
            current_passage,
        ))
    }

    pub fn start_skill_turn(
        &mut self,
        skill_id: &str,
        current_passage: &str,
    ) -> Result<(String, Vec<serde_json::Value>), Error> {
        let skill = self
            .get_skills()
            .into_iter()
            .find(|s| s.id == skill_id)
            .ok_or_else(|| Error::Message(format!("Skill '{}' not found", skill_id)))?;
        let kickoff = if skill.first_message.trim().is_empty() {
            format!("请开始「{}」。", skill.name)
        } else {
            skill.first_message.clone()
        };
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        session.plaintext.session.add_user_message(kickoff.clone());
        session.dirty = true;
        let mut messages = build_agent_messages(
            &session.plaintext.workspace,
            &session.copilot_settings,
            &session.plaintext.session.messages,
            current_passage,
        );
        if !skill.system_prompt_addition.trim().is_empty() {
            messages.push(serde_json::json!({
                "role": "system",
                "content": skill.system_prompt_addition,
            }));
        }
        Ok((kickoff, messages))
    }

    pub fn get_skills(&self) -> Vec<Skill> {
        match self.current_session.as_ref() {
            Some(s) => get_all_skills(&s.copilot_settings.custom_skills),
            None => get_builtin_skills(),
        }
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

    /// Add the user message to the agent session and return API messages for one
    /// single-turn LLM streaming request. Pass the streamed text to `finish_agent_response`
    /// to record the assistant message and any `<<TOOL_CALL...>>` calls.
    pub fn prepare_agent_message(
        &mut self,
        prompt: &str,
        current_passage: &str,
    ) -> Result<Vec<serde_json::Value>, Error> {
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        session
            .plaintext
            .session
            .add_user_message(prompt.to_string());
        session.dirty = true;
        Ok(build_agent_messages(
            &session.plaintext.workspace,
            &session.copilot_settings,
            &session.plaintext.session.messages,
            current_passage,
        ))
    }

    pub fn finish_agent_response(&mut self, full_response: &str) -> Result<SessionMessage, Error> {
        let (remaining_content, parsed_tool_calls) = parse_tool_calls(full_response);
        let tool_calls = to_session_tool_calls(parsed_tool_calls);
        let session = self.current_session.as_mut().ok_or(Error::NoFileOpen)?;
        let msg = session
            .plaintext
            .session
            .add_assistant_message(remaining_content, Some(tool_calls));
        session.dirty = true;
        Ok(msg)
    }

    pub fn prepare_copilot_message(
        &self,
        prompt: &str,
        current_passage: &str,
    ) -> Result<Vec<serde_json::Value>, Error> {
        let (settings, workspace) = match self.current_session.as_ref() {
            Some(s) => (s.copilot_settings.clone(), s.plaintext.workspace.clone()),
            None => (CopilotSettings::default(), Workspace::default()),
        };
        Ok(build_copilot_messages(
            &workspace,
            &settings,
            prompt,
            current_passage,
        ))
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
    use crate::data_structures::IMAGE_SEP;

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

        core.update_copilot_settings(CopilotSettings {
            background: "背景设定".to_string(),
            ..CopilotSettings::default()
        })
        .unwrap();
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
        assert!(reopened.passages.iter().any(|p| p.content == "正文内容"));
        assert_eq!(
            reopened
                .passages
                .iter()
                .filter(|p| p.title == AI_PASSAGE_NAME)
                .count(),
            1
        );
        assert_eq!(core.load_ai_settings().unwrap().background, "背景设定");
    }

    #[test]
    fn test_editor_passage_and_dot_ai_protection() {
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

        core.remove_passage(0).unwrap();
        assert_eq!(core.get_passages().unwrap().len(), 2);

        let settings = CopilotSettings::default();
        core.save_ai_settings(settings).unwrap();
        let ai_idx = core
            .get_passages()
            .unwrap()
            .iter()
            .position(|p| p.title == AI_PASSAGE_NAME)
            .unwrap();
        assert!(core.update_passage_title(ai_idx, "rename").is_err());
        assert!(core.remove_passage(ai_idx).is_err());
        assert!(core.set_current_passage(99).is_err());
        assert!(core.move_passage(0, 999).is_err());
    }

    #[test]
    fn test_images_dedup_delete_and_references() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = make_core(&dir);
        open_session_with_passages(&mut core);

        let d1 = core.insert_image(&[1, 2, 3]).unwrap();
        let d2 = core
            .insert_image_base64(&crate::encode::base64_encode([4, 5, 6]))
            .unwrap();
        let d1_again = core.insert_image(&[1, 2, 3]).unwrap();
        assert_eq!(d1, d1_again);
        assert_eq!(core.get_images().unwrap().len(), 2);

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

        let mut pt_a =
            PlainText::from_passages(vec![Passage::new(0, "A".to_string(), "a".to_string())]);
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
        assert_eq!(core.get_passages().unwrap().len(), 2);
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

        let saved = std::fs::read_to_string(dir.path().join("config.toml")).unwrap();
        let parsed: Config = toml::from_str(&saved).unwrap();
        assert_eq!(parsed.font_size, 20.0);
        assert_eq!(parsed.theme, "light");
    }

    #[test]
    fn test_workspace_and_session_management() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = make_core(&dir);
        open_session_with_passages(&mut core);

        let alice = core.add_character("Alice", "Hero").unwrap();
        let bob = core.add_character("Bob", "Friend").unwrap();
        let rel = core
            .add_relationship(alice.id, bob.id, "friend", "Best friends")
            .unwrap();
        core.update_relationship(rel.id, Some("rival".to_string()), None)
            .unwrap();
        assert_eq!(
            core.get_relationships().unwrap()[0].relationship_type,
            "rival"
        );

        core.set_kv("plot1", "opening", "plot", "").unwrap();
        assert_eq!(core.get_kv_store().unwrap().len(), 1);
        core.delete_kv("plot1").unwrap();

        core.confirm_tool_call("missing", true).unwrap_err();
        core.remove_character(alice.id).unwrap();
        assert!(core.get_relationships().unwrap().is_empty());

        let m = core
            .current_session
            .as_mut()
            .unwrap()
            .plaintext
            .session
            .add_user_message("hello".to_string());
        core.edit_session_message(m.id, "edited").unwrap();
        assert_eq!(core.get_session().unwrap().messages[0].content, "edited");
        core.compress_session("Summary: x").unwrap();
        assert_eq!(core.get_session().unwrap().get_messages_for_api().len(), 0);
        core.clear_session().unwrap();
        assert!(core.get_session().unwrap().messages.is_empty());
        core.delete_session_message(999).unwrap_err();
    }

    #[test]
    fn test_confirm_and_execute_tool_state_machine() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = make_core(&dir);
        open_session_with_passages(&mut core);

        core.prepare_agent_message("append text", "Content 1")
            .unwrap();
        let mock_llm = "好的 <<TOOL_CALL{\"name\": \"continue_writing\", \"arguments\": {\"passage_index\": 0, \"text\": \"，中文续写\"}}TOOL_CALL>>";
        let msg = core.finish_agent_response(mock_llm).unwrap();
        assert_eq!(msg.content, "好的");
        let tc = msg.tool_calls.as_ref().unwrap()[0].clone();
        assert_eq!(tc.status, ToolCallStatus::Pending);
        assert_eq!(core.get_pending_tool_calls().unwrap().len(), 1);

        assert!(core.execute_confirmed_tool(&tc.id).is_err());
        core.confirm_tool_call(&tc.id, true).unwrap();
        let res = core.execute_confirmed_tool(&tc.id).unwrap();
        assert!(res.success, "tool failed: {:?}", res.error);
        assert_eq!(
            core.get_passages().unwrap()[0].content,
            "Content 1，中文续写"
        );
        assert!(core.execute_confirmed_tool(&tc.id).is_err());
        assert!(core.get_pending_tool_calls().unwrap().is_empty());

        // Auto-execute tool is already Confirmed and can run directly.
        let msg2 = core.finish_agent_response("<<TOOL_CALL{\"name\": \"read_passage\", \"arguments\": {\"passage_index\": 0}}TOOL_CALL>>").unwrap();
        let tc2 = msg2.tool_calls.as_ref().unwrap()[0].clone();
        assert_eq!(tc2.status, ToolCallStatus::Confirmed);
        let res2 = core.execute_confirmed_tool(&tc2.id).unwrap();
        assert!(res2.success);

        // Cancelled confirmation-required tool cannot run.
        let msg3 = core.finish_agent_response("<<TOOL_CALL{\"name\": \"set_kv\", \"arguments\": {\"key\": \"k\", \"value\": \"v\"}}TOOL_CALL>>").unwrap();
        let tc3 = msg3.tool_calls.as_ref().unwrap()[0].clone();
        core.confirm_tool_call(&tc3.id, false).unwrap();
        assert!(core.execute_confirmed_tool(&tc3.id).is_err());
        assert!(core.get_kv_store().unwrap().is_empty());

        // update_ai_settings syncs .ai passage via AppCore executor.
        let msg4 = core.finish_agent_response("<<TOOL_CALL{\"name\": \"update_ai_settings\", \"arguments\": {\"background\": \"赛博朋克\"}}TOOL_CALL>>").unwrap();
        let tc4 = msg4.tool_calls.as_ref().unwrap()[0].clone();
        core.confirm_tool_call(&tc4.id, true).unwrap();
        assert!(core.execute_confirmed_tool(&tc4.id).unwrap().success);
        assert_eq!(core.load_ai_settings().unwrap().background, "赛博朋克");
        assert!(
            core.get_passages()
                .unwrap()
                .iter()
                .any(|p| p.title == AI_PASSAGE_NAME && p.content.contains("赛博朋克"))
        );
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
}

#[cfg(test)]
mod legacy_command_tests {
    use super::*;
    use sha2::Digest;

    fn create_test_session() -> EditorSession {
        let plaintext = PlainText::from_passages(vec![
            Passage::new(0, "Title 1".to_string(), "Content 1".to_string()),
            Passage::new(1, "Title 2".to_string(), "Content 2".to_string()),
        ]);
        EditorSession::new("test_file".to_string(), plaintext, "password".to_string())
    }

    fn core_for_temp(dir: &tempfile::TempDir) -> AppCore {
        let config = Config {
            data_dir: dir.path().to_string_lossy().to_string(),
            ..Config::default()
        };
        AppCore::with_config_path(config, dir.path().join("config.toml"))
    }

    #[test]
    fn test_encrypt_decrypt_roundtrip_cmd() {
        let plaintext = PlainText::from_passages(vec![Passage::new(
            0,
            "Title".to_string(),
            "Content".to_string(),
        )]);
        let password = "test_password";
        let ciphertext = plaintext.encrypt(password);
        let decrypted = PlainText::decrypt(password, &ciphertext).unwrap();
        assert_eq!(plaintext.num_passages(), decrypted.num_passages());
    }

    #[test]
    fn test_change_password_logic() {
        let plaintext = PlainText::from_passages(vec![Passage::new(
            0,
            "Title".to_string(),
            "Content".to_string(),
        )]);
        let old_password = "old_pass";
        let new_password = "new_pass";

        let ciphertext_old = plaintext.encrypt(old_password);
        let ciphertext_new = plaintext.encrypt(new_password);

        assert_ne!(ciphertext_old, ciphertext_new);

        let decrypted_with_new = PlainText::decrypt(new_password, &ciphertext_new).unwrap();
        assert_eq!(decrypted_with_new.num_passages(), 1);
    }

    #[test]
    fn test_config_update() {
        let config = Config {
            font_size: 20.0,
            theme: "light".to_string(),
            ..Default::default()
        };
        assert_eq!(config.font_size, 20.0);
        assert_eq!(config.theme, "light");
    }

    #[test]
    fn test_update_passage_content() {
        let mut session = create_test_session();
        session.plaintext.set_content(0, "New Content".to_string());
        session.dirty = true;
        assert_eq!(
            session.plaintext.content_of_passage(0),
            Some(&"New Content".to_string())
        );
        assert!(session.dirty);
    }

    #[test]
    fn test_add_passage() {
        let mut session = create_test_session();
        session.current_passage_index = 0;
        session
            .plaintext
            .insert_new_passage(1, "New Title".to_string());
        assert_eq!(session.plaintext.num_passages(), 3);
        assert_eq!(
            session.plaintext.title_of_passage(1),
            Some("New Title".to_string())
        );
    }

    #[test]
    fn test_remove_passage() {
        let mut session = create_test_session();
        session.plaintext.remove_passage(0);
        assert_eq!(session.plaintext.num_passages(), 1);
        assert_eq!(
            session.plaintext.title_of_passage(0),
            Some("Title 2".to_string())
        );
    }

    #[test]
    fn test_move_passage() {
        let mut session = create_test_session();
        session.plaintext.swap(0, 1);
        assert_eq!(
            session.plaintext.title_of_passage(0),
            Some("Title 2".to_string())
        );
        assert_eq!(
            session.plaintext.title_of_passage(1),
            Some("Title 1".to_string())
        );
    }

    #[test]
    fn test_insert_image() {
        let mut session = EditorSession::new(
            "test".to_string(),
            PlainText::empty(),
            "password".to_string(),
        );
        let image_data = vec![1, 2, 3, 4, 5];
        let digest = format!("{:x}", {
            let mut hasher = sha2::Sha256::new();
            sha2::Digest::update(&mut hasher, &image_data);
            sha2::Digest::finalize(hasher)
        });
        session.plaintext.images_mut().push(image_data.clone());
        session.image_digests.insert(digest.clone(), 0);
        assert_eq!(session.plaintext.num_images(), 1);
        assert!(session.image_digests.contains_key(&digest));
    }

    #[test]
    fn test_list_files_empty() {
        let dir = tempfile::tempdir().unwrap();
        let core = core_for_temp(&dir);
        let files = core.list_files().unwrap();
        assert!(
            files.is_empty(),
            "Expected empty file list, got: {:?}",
            files
        );
    }

    #[test]
    fn test_list_files_with_files() {
        let dir = tempfile::tempdir().unwrap();
        let core = core_for_temp(&dir);
        std::fs::write(dir.path().join("test1.safe"), "").unwrap();
        std::fs::write(dir.path().join("test2.safe"), "").unwrap();
        std::fs::write(dir.path().join("ignore.txt"), "").unwrap();
        let mut files = core.list_files().unwrap();
        files.sort();
        assert_eq!(files, vec!["test1".to_string(), "test2".to_string()]);
    }

    #[test]
    fn test_create_and_open_file() {
        let dir = tempfile::tempdir().unwrap();
        let core = core_for_temp(&dir);
        core.create_file("test_file", "test_password").unwrap();
        let opened = core.open_file("test_file").unwrap();
        assert!(!opened.is_new);
        assert!(!opened.ciphertext.unwrap().is_empty());
    }

    #[test]
    fn test_delete_file() {
        let dir = tempfile::tempdir().unwrap();
        let core = core_for_temp(&dir);
        core.create_file("to_delete", "pw").unwrap();
        assert!(core.open_file("to_delete").is_ok());
        core.delete_file("to_delete").unwrap();
        assert!(core.open_file("to_delete").is_err());
    }

    #[test]
    fn test_tool_results_recorded_and_agent_continuation_messages() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = core_for_temp(&dir);
        core.current_session = Some(crate::state::EditorSession::new(
            "test".to_string(),
            crate::data_structures::PlainText::from_passages(vec![
                crate::data_structures::Passage::new(0, "T1".into(), "C1".into()),
                crate::data_structures::Passage::new(1, "T2".into(), "C2".into()),
            ]),
            "pw".to_string(),
        ));

        let msg = core
            .finish_agent_response(
                "I'll read.\n<<TOOL_CALL{\"name\": \"read_passage\", \"arguments\": {\"passage_index\": 0}}TOOL_CALL>>",
            )
            .unwrap();
        let tc = msg.tool_calls.unwrap().pop().unwrap();
        let res = core.execute_confirmed_tool(&tc.id).unwrap();
        assert!(res.success);
        let session = core.get_session().unwrap();
        assert!(
            session
                .messages
                .iter()
                .any(|m| m.role == "tool" && m.tool_call_id.as_deref() == Some(tc.id.as_str()))
        );

        let msg2 = core
            .finish_agent_response(
                "<<TOOL_CALL{\"name\": \"set_kv\", \"arguments\": {\"key\": \"k\", \"value\": \"v\"}}TOOL_CALL>>",
            )
            .unwrap();
        let tc2 = msg2.tool_calls.unwrap().pop().unwrap();
        core.reject_tool_call(&tc2.id).unwrap();
        assert!(core.get_pending_tool_calls().unwrap().is_empty());

        let cont = core.build_agent_continuation("passage body").unwrap();
        let has_tool_as_user = cont.iter().any(|m| {
            m["role"] == "user"
                && m["content"]
                    .as_str()
                    .is_some_and(|s| s.contains("Tool result for") && s.contains(&tc.id))
        });
        assert!(has_tool_as_user);
        assert!(!cont.iter().any(|m| m["role"] == "tool"));

        core.add_passage("ch3").unwrap();
        let before = core.get_current_passage_index().unwrap();
        core.set_current_passage(2).unwrap();
        core.remove_passage(0).unwrap();
        assert_eq!(core.get_current_passage_index().unwrap(), 1);
        assert!(before < 2 || before >= 1);

        let skills = core.get_skills();
        assert!(!skills.is_empty());
        let (kickoff, skill_msgs) = core.start_skill_turn(&skills[0].id, "ctx").unwrap();
        assert!(!kickoff.is_empty());
        assert!(skill_msgs.iter().any(|m| m["content"] == kickoff));
    }
}
