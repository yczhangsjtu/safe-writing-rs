use std::collections::HashMap;

use sha2::Digest;

use crate::agent::{Session, Workspace};
use crate::copilot::CopilotSettings;
use crate::data_structures::{Passage, PlainText};

pub struct EditorSession {
    pub filename: String,
    pub plaintext: PlainText,
    pub password: String,
    pub current_passage_index: usize,
    pub dirty: bool,
    pub image_digests: HashMap<String, usize>,
    pub copilot_settings: CopilotSettings,
}

impl EditorSession {
    pub fn new(filename: String, plaintext: PlainText, password: String) -> Self {
        let mut image_digests = HashMap::new();
        for (i, image) in plaintext.images().iter().enumerate() {
            let digest = sha256_hex(image);
            image_digests.insert(digest, i);
        }
        let copilot_settings = CopilotSettings::load_from_plaintext(&plaintext);
        Self {
            filename,
            plaintext,
            password,
            current_passage_index: 0,
            dirty: false,
            image_digests,
            copilot_settings,
        }
    }

    pub fn sync_copilot_to_ai_passage(&mut self) {
        self.copilot_settings.save_to_plaintext(&mut self.plaintext);
    }
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = sha2::Sha256::new();
    hasher.update(data);
    format!("{:x}", hasher.finalize())
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct AppStateResponse {
    pub current_file: Option<String>,
    pub passages: Vec<Passage>,
    pub current_passage_index: usize,
    pub is_dirty: bool,
    pub num_images: usize,
    pub copilot_settings: CopilotSettings,
    pub workspace: Workspace,
    pub session: Session,
}

impl AppStateResponse {
    pub fn from_session(session: Option<&EditorSession>) -> Self {
        match session {
            Some(s) => AppStateResponse {
                current_file: Some(s.filename.clone()),
                passages: s.plaintext.passages().clone(),
                current_passage_index: s.current_passage_index,
                is_dirty: s.dirty,
                num_images: s.plaintext.num_images(),
                copilot_settings: s.copilot_settings.clone(),
                workspace: s.plaintext.workspace.clone(),
                session: s.plaintext.session.clone(),
            },
            None => AppStateResponse {
                current_file: None,
                passages: Vec::new(),
                current_passage_index: 0,
                is_dirty: false,
                num_images: 0,
                copilot_settings: CopilotSettings::default(),
                workspace: Workspace::default(),
                session: Session::default(),
            },
        }
    }
}
