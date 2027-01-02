pub mod dialogs;
pub mod images;
pub mod panels;
pub mod theme;

#[cfg(test)]
mod app_tests;

use std::{
    borrow::Cow,
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use chrono::{Local, TimeZone};
use gpui::{
    App, AppContext as _, Bounds, ClickEvent, ClipboardEntry, ClipboardItem, Context, Entity,
    ExternalPaths, FocusHandle, Focusable, InteractiveElement as _, IntoElement, KeyBinding,
    ParentElement as _, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled, Subscription, TaskExt as _, WeakEntity, Window, WindowBounds, actions, div, point, px,
    size,
};
use gpui_kit::base::TextView;
use gpui_kit::component::{
    Icon, Sizable as _, TitleBar,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    resizable::{ResizableState, h_resizable, resizable_panel},
    tooltip::Tooltip,
};
use gpui_kit::prelude::FluentBuilder as _;
use markdown_editor::{BlockEditor, BlockEditorEvent, BlockEditorState, ClipboardPolicy};
use safe_writing_core::{
    AppCore, ChatMessage, FileMode,
    config::{self, Config},
    core::{ConfigUpdate, validate_filename},
    data_structures::PlainText,
    state::sha256_hex,
    sync::{
        DEFAULT_SYNC_PORT, IncomingFile, IncomingKind, PeerInfo, ReceiveRequestEvent, SyncEngine,
        SyncEvent, SyncSettings, classify_incoming, load_sync_settings_file,
        save_sync_settings_file,
    },
};

use crate::{
    dialogs::{LinkEditAction, PasswordPromptMode},
    images::{
        ImageCache, cache_png_image, distinct_sample_png, fallback_image, rebuild_image_cache,
        resolve_cached_image, sample_illustration_png, to_png_bytes,
    },
    panels::gallery::{GalleryEvent, GalleryPanel},
};

const FONT_BYTES: &[u8] = include_bytes!("../assets/LXGWWenKaiGB-Regular.ttf");
actions!(safe_writing, [SaveDocument, LockOrCloseFile,]);

pub(crate) fn import_decrypt_error_message(err: &safe_writing_core::Error) -> String {
    match err {
        safe_writing_core::Error::MacFail(_) => "密码错误，请重试".to_string(),
        safe_writing_core::Error::DecryptionFail => {
            "文件格式无效或内容已损坏（不是有效的三行加密文件）".to_string()
        }
        safe_writing_core::Error::InvalidUTF8
        | safe_writing_core::Error::InvalidPlaintextFormat
        | safe_writing_core::Error::Base64DecodeFail
        | safe_writing_core::Error::InvalidImageFormat
        | safe_writing_core::Error::FailedToParseJson(_) => {
            "密码校验已通过，但文件内部内容格式无法解析".to_string()
        }
        other => format!("读取失败: {other}"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportPassagesStep {
    ChooseFile,
    EnterPassword,
    SelectPassages,
}

#[derive(Clone, Debug, Default)]
pub struct LaunchOptions {
    pub data_dir: Option<PathBuf>,
    pub filename: Option<String>,
    pub password: String,
    pub seed_demo: bool,
    pub smoke_test: bool,
}

pub fn register_app_fonts(cx: &App) -> Result<(), String> {
    cx.text_system()
        .add_fonts(vec![Cow::Borrowed(FONT_BYTES)])
        .map_err(|e| format!("Failed to register bundled font: {e}"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum DirtyGuardAction {
    SwitchFile(String),
    NewFile(String),
    CloseWindow,
}

#[derive(Clone)]
struct PassageDragData {
    from_index: usize,
    title: SharedString,
}

struct PassageDragGhost {
    title: SharedString,
}

impl Render for PassageDragGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = theme::palette(cx);
        div()
            .px_3()
            .py_1p5()
            .rounded(px(6.))
            .bg(pal.bg_modal)
            .border_1()
            .border_color(pal.accent)
            .text_color(pal.text_primary)
            .text_sm()
            .child(self.title.clone())
    }
}

pub fn build_core(data_dir: Option<&Path>) -> Result<(AppCore, PathBuf), String> {
    match data_dir {
        Some(dir) => {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            let config_path = dir.join("config.toml");
            let mut cfg = if config_path.exists() {
                std::fs::read_to_string(&config_path)
                    .ok()
                    .and_then(|s| toml::from_str::<Config>(&s).ok())
                    .unwrap_or_default()
            } else {
                Config {
                    theme: "dark".to_string(),
                    font_size: 18.0,
                    ..Default::default()
                }
            };
            cfg.data_dir = dir.to_string_lossy().into_owned();
            Ok((
                AppCore::with_config_path(cfg, config_path.clone()),
                config_path,
            ))
        }
        None => {
            let cfg = config::load_or_create_config();
            let path = config::get_config_file_path();
            Ok((AppCore::with_config_path(cfg, path.clone()), path))
        }
    }
}

pub fn prepare_session(
    data_dir: &Path,
    filename: &str,
    password: &str,
    seed_demo: bool,
) -> Result<(AppCore, usize, String), String> {
    std::fs::create_dir_all(data_dir).map_err(|e| e.to_string())?;
    let config = Config {
        data_dir: data_dir.to_string_lossy().into_owned(),
        theme: "dark".to_string(),
        font_size: 18.0,
        ..Default::default()
    };
    let config_path = data_dir.join("config.toml");
    let mut core = AppCore::with_config_path(config, config_path);
    let files = core.list_files().map_err(|e| e.to_string())?;
    let created_new = !files.iter().any(|f| f == filename);
    if created_new {
        core.create_file(filename, password)
            .map_err(|e| e.to_string())?;
    }
    core.open_and_decrypt(filename, password)
        .map_err(|e| e.to_string())?;

    let passages = core.get_passages().map_err(|e| e.to_string())?;
    let index = if passages.is_empty() {
        core.add_passage("第一章").map_err(|e| e.to_string())?
    } else {
        0
    };

    if created_new && seed_demo {
        let png = sample_illustration_png();
        let digest = core.insert_image(&png).map_err(|e| e.to_string())?;
        let demo_md = format!(
            "# 章节标题\n\n这是第一段中文正文，包含**加粗**、*斜体*和行内公式 $E = mc^2$。\n\n![示例插图]({digest})\n\n## 场景要点\n\n- [x] 加密笔记本已就绪\n- [ ] 继续打磨情节\n\n| 角色 | 目标 |\n| :--- | :--- |\n| 林晚 | 找回手稿 |\n| 陈默 | 守住秘密 |\n\n$$\n\\sum_{{i=1}}^{{n}} i = \\frac{{n(n+1)}}{{2}}\n$$\n\n```rust\nfn main() {{\n    println!(\"pure rust\");\n}}\n"
        );
        core.update_passage_content(index, demo_md)
            .map_err(|e| e.to_string())?;
        core.encrypt_and_save().map_err(|e| e.to_string())?;
    }

    core.set_current_passage(index).map_err(|e| e.to_string())?;
    let source = core
        .get_passages()
        .map_err(|e| e.to_string())?
        .get(index)
        .map(|p| p.content.clone())
        .unwrap_or_default();
    Ok((core, index, source))
}

#[derive(Clone)]
pub struct SyncPendingIncoming {
    pub incoming: IncomingFile,
    pub kind: IncomingKind,
    pub existing_hash: Option<String>,
    pub identical: bool,
}

pub struct SafeWritingView {
    pub core: Entity<AppCore>,
    pub config_path: PathBuf,
    pub editor: Entity<BlockEditorState>,
    pub title_input: Entity<InputState>,
    pub chat_input: Entity<TextareaState>,
    pub chat_edit_input: Entity<TextareaState>,
    pub chat_scroll: ScrollHandle,
    pub editing_chat_message_id: Option<usize>,
    pub confirm_delete_chat_id: Option<usize>,
    chat_menu_open: Option<usize>,
    chat_menu_pos: gpui::Point<gpui::Pixels>,
    pending_chat_input_clear: bool,
    pending_chat_edit_set: Option<String>,
    pending_chat_scroll_bottom: bool,
    pub scroll: ScrollHandle,
    pub image_cache: ImageCache,
    fallback_image: Arc<gpui::Image>,
    pub passage_index: usize,
    current_passage_id: Option<usize>,
    pending_title_set: Option<String>,
    pub gallery_visible: bool,
    passage_menu_open: Option<usize>,
    passage_menu_open_up: bool,
    pub drag_insert_slot: Option<usize>,
    pub import_passages_open: bool,
    import_step: ImportPassagesStep,
    import_candidates: Vec<String>,
    import_source_file: Option<String>,
    import_password_input: Entity<InputState>,
    import_error: Option<String>,
    import_source_plaintext: Option<PlainText>,
    import_selected: Vec<bool>,
    import_list_scroll: ScrollHandle,
    pub gallery_view: Option<Entity<GalleryPanel>>,
    gallery_sub: Option<Subscription>,
    resizable_state: Entity<ResizableState>,
    pub status: SharedString,
    pub status_is_error: bool,
    files: Vec<String>,
    file_scroll: ScrollHandle,
    passage_scroll: ScrollHandle,
    known_image_count: usize,
    allow_close: bool,
    sync_cfg: SyncSettings,
    receive_requests: VecDeque<ReceiveRequestEvent>,
    sync_settings_file_path: PathBuf,
    sync_engine: Option<SyncEngine>,
    sync_poll_started: bool,
    pub sync_peers: Vec<PeerInfo>,
    pub sync_overlay_open: bool,
    pub sync_port_input: Entity<InputState>,
    pub sync_name_input: Entity<InputState>,
    sync_peers_scroll: ScrollHandle,
    send_picker_scroll: ScrollHandle,
    pub file_action_menu_target: Option<String>,
    pub send_device_picker_target: Option<String>,
    pub sync_status: SharedString,
    sync_incoming_queue: VecDeque<SyncPendingIncoming>,
    pub active_sync_incoming: Option<SyncPendingIncoming>,
    pending_sync_rename_set: Option<String>,
    pub confirm_overwrite_warning: bool,
    pub sync_rename_input: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl SafeWritingView {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        core: AppCore,
        config_path: PathBuf,
    ) -> Self {
        let image_cache: ImageCache = Arc::new(std::sync::RwLock::new(HashMap::new()));
        rebuild_image_cache(&core, &image_cache);
        let known_image_count = image_cache.read().map(|m| m.len()).unwrap_or(0);
        let files = core.list_files().unwrap_or_default();

        let mut initial_index = 0usize;
        let mut initial_source = String::new();
        let mut initial_title = String::new();
        let mut initial_passage_id = None;
        if let Ok(passages) = core.get_passages()
            && !passages.is_empty()
        {
            let cur = core
                .get_current_passage_index()
                .ok()
                .filter(|&i| i < passages.len())
                .or(Some(0));
            if let Some(idx) = cur {
                initial_index = idx;
                initial_source = passages[idx].content.clone();
                initial_title = passages[idx].title.clone();
                initial_passage_id = Some(passages[idx].id);
            }
        }
        let has_session = core.current_session.is_some();
        let editor_readonly = !has_session;

        let scroll = ScrollHandle::new();
        let editor = cx.new(|cx| {
            let mut state = BlockEditorState::new(window, cx)
                .with_source(&initial_source)
                .with_clipboard_policy(ClipboardPolicy::Host);
            state.set_scroll_handle(scroll.clone());
            state.set_readonly(editor_readonly, cx);
            state
        });
        let title_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Untitled")
                .default_value(initial_title)
        });
        let chat_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Type a message... (Enter to send, Shift+Enter for newline)")
                .rows(2)
                .auto_grow(2, 6)
                .submit_on_enter(true)
        });
        let chat_edit_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Edit message...")
                .rows(3)
                .auto_grow(2, 12)
        });
        let chat_scroll = ScrollHandle::new();
        let is_initial_chat = has_session && core.get_file_mode() == FileMode::Chat;

        let core_entity = cx.new(|_| core);
        core_entity.update(cx, |c, _| {
            if has_session {
                let _ = c.set_current_passage(initial_index);
            }
        });

        let cfg_dir = config_path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));
        let (sync_cfg, sync_settings_file_path) =
            load_sync_settings_file(&config_path, cfg_dir.join("sync_last_sent.json"));
        let sync_port_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("端口")
                .default_value(sync_cfg.port.to_string())
        });
        let sync_name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("本机名称")
                .default_value(sync_cfg.name.clone())
        });
        let sync_rename_input = cx.new(|cx| InputState::new(window, cx).placeholder("新文件名"));
        let import_password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("输入密码")
                .masked(true)
        });

        let mut this = Self {
            core: core_entity.clone(),
            config_path,
            editor: editor.clone(),
            title_input: title_input.clone(),
            chat_input: chat_input.clone(),
            chat_edit_input: chat_edit_input.clone(),
            chat_scroll: chat_scroll.clone(),
            editing_chat_message_id: None,
            confirm_delete_chat_id: None,
            chat_menu_open: None,
            chat_menu_pos: point(px(0.), px(0.)),
            pending_chat_input_clear: true,
            pending_chat_edit_set: None,
            pending_chat_scroll_bottom: is_initial_chat,
            scroll,
            image_cache,
            fallback_image: fallback_image(),
            passage_index: initial_index,
            current_passage_id: initial_passage_id,
            pending_title_set: None,
            gallery_visible: false,
            passage_menu_open: None,
            drag_insert_slot: None,
            passage_menu_open_up: false,
            import_passages_open: false,
            import_step: ImportPassagesStep::ChooseFile,
            import_candidates: Vec::new(),
            import_source_file: None,
            import_password_input,
            import_error: None,
            import_source_plaintext: None,
            import_selected: Vec::new(),
            import_list_scroll: ScrollHandle::new(),
            gallery_view: None,
            gallery_sub: None,
            resizable_state: cx.new(|_| ResizableState::default()),
            status: SharedString::default(),
            status_is_error: false,
            files,
            file_scroll: ScrollHandle::new(),
            passage_scroll: ScrollHandle::new(),
            known_image_count,
            allow_close: false,
            sync_cfg,
            receive_requests: VecDeque::new(),
            sync_settings_file_path,
            sync_engine: None,
            sync_poll_started: false,
            sync_peers: Vec::new(),
            sync_overlay_open: false,
            sync_port_input,
            sync_name_input,
            sync_peers_scroll: ScrollHandle::new(),
            send_picker_scroll: ScrollHandle::new(),
            file_action_menu_target: None,
            send_device_picker_target: None,
            sync_status: "".into(),
            sync_incoming_queue: VecDeque::new(),
            active_sync_incoming: None,
            pending_sync_rename_set: None,
            confirm_overwrite_warning: false,
            sync_rename_input,
            _subscriptions: Vec::new(),
        };

        let editor_sub = cx.subscribe_in(
            &editor,
            window,
            |this, editor, event: &BlockEditorEvent, window, cx| match event {
                BlockEditorEvent::Changed { .. } => {
                    this.sync_from_editor(editor, cx);
                }
                BlockEditorEvent::PasteRequested { request, item } => {
                    this.handle_paste(request, item, editor, cx);
                }
                BlockEditorEvent::EditLinkRequested { url } => {
                    let cur = url.as_ref().map(|u| u.to_string());
                    let weak = cx.entity().downgrade();
                    dialogs::open_link_editor(window, cx, cur, move |action, window, cx| {
                        if let Some(view) = weak.upgrade() {
                            view.update(cx, |this, cx| this.apply_link_edit(action, window, cx));
                        }
                    });
                }
                BlockEditorEvent::LinkClicked { url } => {
                    let link = url.to_string();
                    if link.starts_with("https://") || link.starts_with("http://") {
                        cx.open_url(&link);
                    }
                }
                _ => {}
            },
        );
        this._subscriptions.push(editor_sub);

        let title_sub = cx.subscribe_in(
            &title_input,
            window,
            |this, input, ev: &InputEvent, _window, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.on_title_input_changed(input, cx);
                }
            },
        );
        this._subscriptions.push(title_sub);

        let chat_sub = cx.subscribe_in(
            &chat_input,
            window,
            |this, _input, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { shift: false, .. } = ev {
                    this.send_chat_from_input(window, cx);
                }
            },
        );
        this._subscriptions.push(chat_sub);

        let import_pw_input = this.import_password_input.clone();
        let import_pw_sub = cx.subscribe_in(
            &import_pw_input,
            window,
            |this, _input, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { shift: false, .. })
                    && this.import_passages_open
                    && this.import_step == ImportPassagesStep::EnterPassword
                {
                    this.submit_import_password(window, cx);
                }
            },
        );
        this._subscriptions.push(import_pw_sub);

        let core_sub = cx.observe(&this.core, |this, core_ent, cx| {
            this.on_core_observed(core_ent, cx);
        });
        this._subscriptions.push(core_sub);

        let weak_close = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let Some(view) = weak_close.upgrade() else {
                return true;
            };
            view.update(cx, |this, cx| {
                if this.allow_close || !this.is_dirty(cx) {
                    return true;
                }
                this.prompt_unsaved_guard(DirtyGuardAction::CloseWindow, window, cx);
                false
            })
        });

        this
    }

    fn on_title_input_changed(&mut self, input: &Entity<InputState>, cx: &mut Context<Self>) {
        if !self.has_session(cx) {
            return;
        }
        let title = input.read(cx).value().to_string();
        if title.trim().is_empty() {
            return;
        }
        let idx = self.passage_index;
        self.core.update(cx, |core, _cx| {
            let _ = core.update_passage_title(idx, title);
        });
        cx.notify();
    }

    pub fn request_close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_dirty(cx) {
            self.allow_close = true;
            window.remove_window();
        } else {
            self.prompt_unsaved_guard(DirtyGuardAction::CloseWindow, window, cx);
        }
    }

    pub fn is_dirty(&self, cx: &App) -> bool {
        self.core.read(cx).is_dirty().unwrap_or(false)
    }

    pub fn has_session(&self, cx: &App) -> bool {
        self.core.read(cx).current_session.is_some()
    }

    fn on_core_observed(&mut self, core_ent: Entity<AppCore>, cx: &mut Context<Self>) {
        let (has_session, passages, cur_session_idx, current_img_count) = {
            let core = core_ent.read(cx);
            (
                core.current_session.is_some(),
                core.get_passages().unwrap_or_default(),
                core.get_current_passage_index().unwrap_or(0),
                core.images().map(|i| i.len()).unwrap_or(0),
            )
        };
        self.files = core_ent.read(cx).list_files().unwrap_or_default();
        if !has_session {
            self.current_passage_id = None;
            self.gallery_visible = false;
            let editor_empty = self.editor.read(cx).source().is_empty();
            if !editor_empty || !self.editor.read(cx).is_readonly() {
                self.editor.update(cx, |ed, cx| {
                    ed.set_readonly(true, cx);
                    let _ = ed.set_source("", cx);
                });
            }
            cx.notify();
            return;
        }

        if passages.is_empty() {
            self.current_passage_id = None;
            cx.notify();
            return;
        }

        let matched_idx = self
            .current_passage_id
            .and_then(|pid| passages.iter().position(|p| p.id == pid));
        let idx = matched_idx.unwrap_or(cur_session_idx.min(passages.len() - 1));
        let idx_changed = idx != self.passage_index;
        self.passage_index = idx;
        self.current_passage_id = Some(passages[idx].id);
        if idx_changed {
            self.gallery_visible = false;
            self.passage_menu_open = None;
        }

        self.pending_title_set = Some(passages[idx].title.clone());
        let editor_md = self.editor.read(cx).source();
        if (idx_changed || passages[idx].content != editor_md)
            && !self.editor.read(cx).is_composing()
        {
            let next = passages[idx].content.clone();
            self.editor.update(cx, |ed, cx| {
                if ed.is_readonly() {
                    ed.set_readonly(false, cx);
                }
                let _ = ed.set_source(&next, cx);
            });
        }

        if current_img_count != self.known_image_count {
            rebuild_image_cache(core_ent.read(cx), &self.image_cache);
            self.known_image_count = current_img_count;
        }
        cx.notify();
    }

    fn sync_from_editor(&mut self, editor: &Entity<BlockEditorState>, cx: &mut Context<Self>) {
        if !self.has_session(cx) || self.gallery_visible {
            return;
        }
        let markdown = editor.read(cx).source();
        let idx = self.passage_index;
        self.core.update(cx, |core, _cx| {
            let _ = core.update_passage_content(idx, markdown);
        });
        cx.notify();
    }

    pub fn handle_paste(
        &mut self,
        request: &markdown_editor::PasteRequest,
        item: &ClipboardItem,
        editor: &Entity<BlockEditorState>,
        cx: &mut Context<Self>,
    ) {
        if !self.has_session(cx) {
            editor.update(cx, |ed, cx| {
                ed.apply_paste(request, item.text().map(|s| s.to_string()).as_deref(), cx)
            });
            return;
        }
        let mut inserted = Vec::new();
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(img) => {
                    if let Some(png) = to_png_bytes(&img.bytes)
                        && let Ok(digest) = self.insert_png_bytes_into_core(&png, cx)
                    {
                        inserted.push(format!("![image]({digest})"));
                    }
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    for path in paths.paths() {
                        if let Ok(bytes) = std::fs::read(path)
                            && let Some(png) = to_png_bytes(&bytes)
                            && let Ok(digest) = self.insert_png_bytes_into_core(&png, cx)
                        {
                            let name = path
                                .file_stem()
                                .map(|s| s.to_string_lossy().replace(['[', ']'], ""))
                                .unwrap_or_else(|| "image".to_string());
                            inserted.push(format!("![{name}]({digest})"));
                        }
                    }
                }
                ClipboardEntry::String(_) => {}
            }
        }

        let replacement = if !inserted.is_empty() {
            Some(inserted.join("\n\n"))
        } else {
            item.text().map(|s| s.to_string())
        };
        let applied = editor.update(cx, |ed, cx| {
            ed.apply_paste(request, replacement.as_deref(), cx)
        });
        if applied {
            let current = editor.read(cx).source();
            let idx = self.passage_index;
            self.core.update(cx, |core, _cx| {
                let _ = core.update_passage_content(idx, current);
            });
        }
        cx.notify();
    }

    fn insert_png_bytes_into_core(
        &mut self,
        png: &[u8],
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let res = self.core.update(cx, |core, _cx| {
            core.insert_image(png).map_err(|e| e.to_string())
        });
        if let Ok(digest) = &res {
            cache_png_image(&self.image_cache, digest, png);
            self.known_image_count = self.image_cache.read().map(|m| m.len()).unwrap_or(0);
        }
        res
    }

    pub fn save(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        if !self.has_session(cx) {
            return Err("No file open".to_string());
        }
        if self.is_chat_mode(cx) {
            let res = self.core.update(cx, |core, _cx| {
                core.encrypt_and_save().map_err(|e| e.to_string())
            });
            match &res {
                Ok(()) => {
                    self.status = "Saved".into();
                    self.status_is_error = false;
                }
                Err(e) => {
                    self.status = format!("Save failed: {e}").into();
                    self.status_is_error = true;
                }
            }
            cx.notify();
            return res;
        }
        if !self.gallery_visible {
            let markdown = self.editor.read(cx).source();
            let idx = self.passage_index;
            self.core.update(cx, |core, _cx| {
                let _ = core.update_passage_content(idx, markdown);
            });
        }
        let res = self.core.update(cx, |core, _cx| {
            core.encrypt_and_save().map_err(|e| e.to_string())
        });
        match &res {
            Ok(()) => {
                self.status = "Saved".into();
                self.status_is_error = false;
            }
            Err(e) => {
                self.status = format!("Save failed: {e}").into();
                self.status_is_error = true;
            }
        }
        cx.notify();
        res
    }

    pub fn lock_current_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.core.update(cx, |core, cx| {
            let _ = core.close_file();
            cx.notify();
        });
        self.editor.update(cx, |ed, cx| {
            ed.set_readonly(true, cx);
            let _ = ed.set_source("", cx);
        });
        rebuild_image_cache(self.core.read(cx), &self.image_cache);
        self.known_image_count = 0;
        self.current_passage_id = None;
        self.passage_index = 0;
        self.gallery_visible = false;
        self.passage_menu_open = None;
        self.import_passages_open = false;
        self.import_source_plaintext = None;
        self.gallery_view = None;
        self.gallery_sub = None;
        self.editing_chat_message_id = None;
        self.confirm_delete_chat_id = None;
        self.chat_menu_open = None;
        self.pending_chat_input_clear = true;
        self.status = SharedString::default();
        self.status_is_error = false;
        let _ = window;
        cx.notify();
    }

    /// Lock shortcut (Ctrl+L on Linux/Windows, Cmd+L on macOS): lock immediately if clean, or save first then lock.
    pub fn lock_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_dirty(cx) {
            if self.save(cx).is_ok() {
                self.lock_current_file(window, cx);
            }
        } else {
            self.lock_current_file(window, cx);
        }
    }

    pub fn switch_passage(&mut self, index: usize, cx: &mut Context<Self>) -> Result<(), String> {
        if !self.has_session(cx) {
            return Err("No file open".to_string());
        }
        self.gallery_visible = false;
        self.passage_menu_open = None;
        self.load_passage_from_core(index, cx)
    }

    fn load_passage_from_core(
        &mut self,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let (source, id, title) = self.core.update(cx, |core, _cx| {
            core.set_current_passage(index).map_err(|e| e.to_string())?;
            let passages = core.get_passages().map_err(|e| e.to_string())?;
            passages
                .get(index)
                .map(|p| (p.content.clone(), p.id, p.title.clone()))
                .ok_or_else(|| format!("Passage index {index} out of bounds"))
        })?;
        self.passage_index = index;
        self.current_passage_id = Some(id);
        self.editor.update(cx, |ed, cx| {
            if ed.is_readonly() {
                ed.set_readonly(false, cx);
            }
            let _ = ed.set_source(&source, cx);
        });
        self.pending_title_set = Some(title);
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
        Ok(())
    }

    pub fn timestamp_title() -> String {
        Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
    }

    pub fn create_passage(&mut self, title: &str, cx: &mut Context<Self>) -> Result<usize, String> {
        let new_index = self.core.update(cx, |core, _cx| {
            core.add_passage(title.to_string())
                .map_err(|e| e.to_string())
        })?;
        self.switch_passage(new_index, cx)?;
        Ok(new_index)
    }

    pub fn add_timestamp_passage(&mut self, cx: &mut Context<Self>) {
        if let Err(e) = self.create_passage(&Self::timestamp_title(), cx) {
            self.status = format!("Add passage failed: {e}").into();
            self.status_is_error = true;
            cx.notify();
        }
    }

    fn regular_passage_indices(&self, cx: &App) -> Vec<usize> {
        let len = self
            .core
            .read(cx)
            .get_passages()
            .map(|p| p.len())
            .unwrap_or(0);
        (0..len).collect()
    }

    pub fn open_gallery_view(&mut self, cx: &mut Context<Self>) {
        if !self.has_session(cx) {
            return;
        }
        self.gallery_visible = true;
        self.passage_menu_open = None;
        cx.notify();
    }

    pub fn apply_link_edit(
        &mut self,
        action: LinkEditAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let url_arg = match action {
            LinkEditAction::Apply(u) => {
                let trimmed = u.trim().to_string();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed)
                }
            }
            LinkEditAction::Remove => None,
        };
        self.editor.update(cx, |ed, cx| {
            ed.set_link(url_arg.as_deref(), cx);
            ed.focus(window, cx);
        });
        cx.notify();
    }

    pub fn insert_markdown_at_caret(
        &mut self,
        markdown: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.has_session(cx) {
            return;
        }
        let text = markdown.to_string();
        self.editor.update(cx, |ed, cx| {
            ed.paste(ClipboardItem::new_string(text), false, cx);
            ed.focus(window, cx);
        });
        cx.notify();
    }

    fn handle_external_paths(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.has_session(cx) || self.gallery_visible {
            return;
        }
        let mut inserted = Vec::new();
        for path in paths.paths() {
            if let Ok(bytes) = std::fs::read(path)
                && let Some(png) = to_png_bytes(&bytes)
                && let Ok(digest) = self.insert_png_bytes_into_core(&png, cx)
            {
                let name = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().replace(['[', ']'], ""))
                    .unwrap_or_else(|| "image".to_string());
                inserted.push(format!("![{name}]({digest})"));
            }
        }
        if !inserted.is_empty() {
            self.insert_markdown_at_caret(&inserted.join("\n\n"), window, cx);
        }
    }

    pub fn open_file_with_password(
        &mut self,
        filename: &str,
        password: &str,
        new_password: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let cfg = self.core.read(cx).get_config();
        let mut candidate = AppCore::with_config_path(cfg, self.config_path.clone());
        candidate
            .open_and_decrypt(filename, password)
            .map_err(|_| "Incorrect password or corrupted file".to_string())?;
        if let Some(new_pw) = new_password.filter(|s| !s.is_empty()) {
            candidate
                .change_password(password, &new_pw)
                .map_err(|e| format!("Failed to change password: {e}"))?;
        }

        let mode = candidate.get_file_mode();
        self.core.update(cx, |core, cx| {
            core.current_session = candidate.current_session.take();
            cx.notify();
        });
        rebuild_image_cache(self.core.read(cx), &self.image_cache);
        self.known_image_count = self.image_cache.read().map(|m| m.len()).unwrap_or(0);
        self.files = self.core.read(cx).list_files().unwrap_or_default();

        self.gallery_view = None;
        self.gallery_sub = None;
        self.gallery_visible = false;
        self.passage_menu_open = None;
        self.editing_chat_message_id = None;
        self.confirm_delete_chat_id = None;
        self.chat_menu_open = None;
        self.pending_chat_input_clear = true;
        self.pending_chat_edit_set = None;
        self.status = SharedString::default();
        self.status_is_error = false;

        if mode == FileMode::Chat {
            self.passage_index = 0;
            self.current_passage_id = None;
            self.editor.update(cx, |ed, cx| {
                ed.set_readonly(true, cx);
                let _ = ed.set_source("", cx);
            });
            self.pending_title_set = Some(String::new());
            self.pending_chat_scroll_bottom = true;
            self.chat_scroll.scroll_to_bottom();
            cx.notify();
            return Ok(());
        }

        self.editor.update(cx, |ed, cx| {
            if ed.is_readonly() {
                ed.set_readonly(false, cx);
            }
        });
        if self
            .core
            .read(cx)
            .get_passages()
            .map(|p| p.is_empty())
            .unwrap_or(true)
        {
            self.create_passage("New Passage", cx)?;
        } else {
            self.load_passage_from_core(0, cx)?;
        }
        cx.notify();
        Ok(())
    }

    pub fn create_and_open_file(
        &mut self,
        filename: &str,
        password: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.create_and_open_file_with_mode(filename, password, FileMode::Article, cx)
    }

    pub fn create_and_open_file_with_mode(
        &mut self,
        filename: &str,
        password: &str,
        mode: FileMode,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let clean_name = filename
            .trim()
            .strip_suffix(".safe")
            .unwrap_or(filename.trim())
            .to_string();
        self.core
            .read(cx)
            .create_file_with_mode(&clean_name, password, mode)
            .map_err(|e| e.to_string())?;
        self.files = self.core.read(cx).list_files().unwrap_or_default();
        self.open_file_with_password(&clean_name, password, None, cx)
    }

    fn with_dirty_guard(
        &mut self,
        action: DirtyGuardAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_dirty(cx) {
            self.prompt_unsaved_guard(action, window, cx);
        } else {
            self.execute_guard_action(action, window, cx);
        }
    }

    fn prompt_unsaved_guard(
        &mut self,
        action: DirtyGuardAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let weak_save = cx.entity().downgrade();
        let weak_discard = cx.entity().downgrade();
        let action_for_save = action.clone();
        dialogs::open_unsaved_prompt(
            window,
            cx,
            "Current file has unsaved changes. Do you want to save before switching?",
            move |window, cx| {
                if let Some(view) = weak_save.upgrade() {
                    view.update(cx, |this, cx| {
                        if this.save(cx).is_ok() {
                            this.execute_guard_action(action_for_save.clone(), window, cx);
                        }
                    });
                }
            },
            move |window, cx| {
                if let Some(view) = weak_discard.upgrade() {
                    view.update(cx, |this, cx| {
                        this.execute_guard_action(action.clone(), window, cx);
                    });
                }
            },
        );
    }

    fn execute_guard_action(
        &mut self,
        action: DirtyGuardAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            DirtyGuardAction::SwitchFile(name) => {
                self.prompt_unlock_dialog(&name, window, cx);
            }
            DirtyGuardAction::NewFile(name) => {
                self.prompt_create_password_dialog(&name, window, cx);
            }
            DirtyGuardAction::CloseWindow => {
                self.allow_close = true;
                window.remove_window();
            }
        }
    }

    pub fn prompt_new_notebook_flow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        dialogs::open_text_prompt(
            window,
            cx,
            "Create New File",
            "File Name",
            "",
            "Enter file name...",
            false,
            false,
            move |name, window, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        let clean = name
                            .trim()
                            .strip_suffix(".safe")
                            .unwrap_or(name.trim())
                            .to_string();
                        let exists = this.files.iter().any(|f| f == &clean);
                        if exists || clean.is_empty() {
                            return;
                        }
                        this.with_dirty_guard(DirtyGuardAction::NewFile(clean), window, cx);
                    });
                }
            },
        );
    }

    fn prompt_create_password_dialog(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let weak = cx.entity().downgrade();
        let name_owned = name.to_string();
        dialogs::open_new_file_password_prompt(
            window,
            cx,
            name,
            move |password, mode, window, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        this.create_and_open_file_with_mode(&name_owned, &password, mode, cx)?;
                        if mode == FileMode::Chat {
                            let fh = this.chat_input.focus_handle(cx);
                            window.focus(&fh, cx);
                        } else {
                            let fh = this.editor.read(cx).focus_handle(cx);
                            window.focus(&fh, cx);
                        }
                        Ok(())
                    })
                } else {
                    Ok(())
                }
            },
        );
    }

    fn prompt_unlock_dialog(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        let name_owned = name.to_string();
        dialogs::open_password_prompt(
            window,
            cx,
            PasswordPromptMode::Unlock,
            name,
            move |password, new_pw, _window, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        this.open_file_with_password(&name_owned, &password, new_pw, cx)
                    })
                } else {
                    Ok(())
                }
            },
        );
    }

    pub fn is_chat_mode(&self, cx: &App) -> bool {
        self.has_session(cx) && self.core.read(cx).get_file_mode() == FileMode::Chat
    }

    pub fn chat_messages(&self, cx: &App) -> Vec<ChatMessage> {
        self.core.read(cx).get_chat_messages().unwrap_or_default()
    }

    pub fn send_chat_from_input(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.is_chat_mode(cx) {
            return false;
        }
        let text = self.chat_input.read(cx).value().to_string();
        if text.trim().is_empty() {
            return false;
        }
        match self
            .core
            .update(cx, |core, _cx| core.add_chat_message(text))
        {
            Ok(_) => {
                self.chat_input
                    .update(cx, |inp, cx| inp.set_value("", window, cx));
                self.pending_chat_scroll_bottom = true;
                self.chat_scroll.scroll_to_bottom();
                self.status = SharedString::default();
                self.status_is_error = false;
                cx.notify();
                true
            }
            Err(e) => {
                self.status = format!("Send failed: {e}").into();
                self.status_is_error = true;
                cx.notify();
                false
            }
        }
    }

    pub fn send_chat_text(&mut self, text: &str, cx: &mut Context<Self>) -> Result<(), String> {
        self.core.update(cx, |core, _cx| {
            core.add_chat_message(text.to_string())
                .map_err(|e| e.to_string())
        })?;
        self.pending_chat_scroll_bottom = true;
        self.chat_scroll.scroll_to_bottom();
        self.status = SharedString::default();
        cx.notify();
        Ok(())
    }

    pub fn start_edit_chat_message(&mut self, id: usize, cx: &mut Context<Self>) {
        self.chat_menu_open = None;
        if let Some(msg) = self.chat_messages(cx).into_iter().find(|m| m.id == id) {
            self.editing_chat_message_id = Some(id);
            self.confirm_delete_chat_id = None;
            self.pending_chat_edit_set = Some(msg.content);
            cx.notify();
        }
    }

    pub fn save_chat_message_edit(
        &mut self,
        id: usize,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let text = self.chat_edit_input.read(cx).value().to_string();
        self.core.update(cx, |core, _cx| {
            core.update_chat_message(id, text)
                .map_err(|e| e.to_string())
        })?;
        self.editing_chat_message_id = None;
        self.pending_chat_edit_set = None;
        cx.notify();
        Ok(())
    }

    pub fn cancel_edit_chat_message(&mut self, cx: &mut Context<Self>) {
        self.editing_chat_message_id = None;
        self.pending_chat_edit_set = None;
        cx.notify();
    }

    pub fn request_delete_chat_message(&mut self, id: usize, cx: &mut Context<Self>) {
        self.chat_menu_open = None;
        self.confirm_delete_chat_id = Some(id);
        self.editing_chat_message_id = None;
        cx.notify();
    }

    pub fn cancel_delete_chat_message(&mut self, cx: &mut Context<Self>) {
        self.confirm_delete_chat_id = None;
        cx.notify();
    }

    pub fn confirm_delete_chat_message(
        &mut self,
        id: usize,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.core.update(cx, |core, _cx| {
            core.delete_chat_message(id).map_err(|e| e.to_string())
        })?;
        self.confirm_delete_chat_id = None;
        self.editing_chat_message_id = None;
        cx.notify();
        Ok(())
    }

    pub fn format_chat_timestamp(timestamp: i64) -> String {
        Local
            .timestamp_opt(timestamp, 0)
            .single()
            .map(|dt| dt.format("%Y-%m-%d %H:%M:%S").to_string())
            .unwrap_or_else(|| timestamp.to_string())
    }

    pub fn prompt_rename_passage(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current_title = self
            .core
            .read(cx)
            .get_passages()
            .ok()
            .and_then(|p| p.get(index).map(|p| p.title.clone()))
            .unwrap_or_default();
        let weak = cx.entity().downgrade();
        dialogs::open_text_prompt(
            window,
            cx,
            "Rename Passage",
            "Passage Title",
            &current_title,
            "Untitled",
            false,
            false,
            move |title, _window, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        this.core.update(cx, |core, _cx| {
                            let _ = core.update_passage_title(index, title.trim());
                        });
                        if index == this.passage_index {
                            this.pending_title_set = Some(title.trim().to_string());
                        }
                        cx.notify();
                    });
                }
            },
        );
    }

    pub fn remove_passage_at(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let title = self
            .core
            .read(cx)
            .get_passages()
            .ok()
            .and_then(|p| p.get(index).map(|p| p.title.clone()))
            .unwrap_or_default();
        let weak = cx.entity().downgrade();
        dialogs::open_confirm(
            window,
            cx,
            "Delete passage?",
            &title,
            "Delete",
            true,
            move |_window, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |this, cx| {
                        this.delete_passage_now(index, cx);
                    });
                }
            },
        );
    }

    pub fn delete_passage_now(&mut self, index: usize, cx: &mut Context<Self>) {
        let res = self.core.update(cx, |core, _cx| {
            core.remove_passage(index).map_err(|e| e.to_string())
        });
        if let Ok(()) = res {
            self.passage_menu_open = None;
            let passages = self.core.read(cx).get_passages().unwrap_or_default();
            let fresh_regular: Vec<usize> = passages.iter().enumerate().map(|(i, _)| i).collect();
            if fresh_regular.is_empty() {
                let _ = self.create_passage(&Self::timestamp_title(), cx);
            } else {
                let target = fresh_regular
                    .iter()
                    .copied()
                    .find(|&i| i >= index)
                    .unwrap_or(*fresh_regular.last().unwrap());
                let _ = self.load_passage_from_core(target, cx);
            }
        }
        cx.notify();
    }

    pub fn move_passage_drag(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        self.drag_insert_slot = None;
        let num = self
            .core
            .read(cx)
            .get_passages()
            .map(|p| p.len())
            .unwrap_or(0);
        if num > 0 && from < num && to <= num {
            let dest = if to == num {
                num - 1
            } else if from < to {
                to - 1
            } else {
                to
            };
            if from == to || dest == from {
                cx.notify();
                return;
            }
        }
        let res = self.core.update(cx, |core, _cx| {
            core.move_passage(from, to).map_err(|e| e.to_string())
        });
        if res.is_ok() {
            self.sync_current_index_after_reorder(cx);
        }
    }

    fn sync_current_index_after_reorder(&mut self, cx: &mut Context<Self>) {
        let (new_cur, new_id) = {
            let core = self.core.read(cx);
            let passages = core.get_passages().unwrap_or_default();
            let idx = self
                .current_passage_id
                .and_then(|pid| passages.iter().position(|p| p.id == pid))
                .unwrap_or_else(|| {
                    core.get_current_passage_index()
                        .unwrap_or(0)
                        .min(passages.len().saturating_sub(1))
                });
            let id = passages.get(idx).map(|p| p.id);
            (idx, id)
        };
        self.core.update(cx, |core, _cx| {
            let _ = core.set_current_passage(new_cur);
        });
        self.passage_index = new_cur;
        self.current_passage_id = new_id;
        self.passage_menu_open = None;
        cx.notify();
    }

    pub fn move_passage_by(&mut self, delta: isize, cx: &mut Context<Self>) {
        let regular = self.regular_passage_indices(cx);
        let Some(pos) = regular.iter().position(|&i| i == self.passage_index) else {
            return;
        };
        if delta < 0 && pos == 0 {
            return;
        }
        if delta > 0 && pos + 1 >= regular.len() {
            return;
        }
        let from = self.passage_index;
        let to_arg = if delta < 0 {
            regular[pos - 1]
        } else {
            regular[pos + 1] + 1
        };
        let res = self.core.update(cx, |core, _cx| {
            core.move_passage(from, to_arg).map_err(|e| e.to_string())
        });
        if res.is_ok() {
            self.sync_current_index_after_reorder(cx);
        }
    }

    pub fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        let current = self.core.read(cx).get_config().theme;
        let next = if theme::is_dark_theme(&current) {
            "light"
        } else {
            "dark"
        };
        let res = self.core.update(cx, |core, _cx| {
            core.update_config_fields(None, Some(next.to_string()), None, None, None)
                .map_err(|e| e.to_string())
        });
        if res.is_ok() {
            theme::apply_theme(next, cx);
            self.editor.update(cx, |ed, cx| {
                ed.set_editor_style(markdown_editor::BlockEditorStyle::default(), cx);
            });
            cx.notify();
        }
    }

    fn apply_config_update(
        &mut self,
        update: ConfigUpdate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old_dir = self.core.read(cx).get_data_dir();
        let res = self.core.update(cx, |core, _cx| {
            core.update_config(update).map_err(|e| e.to_string())
        });
        if let Ok(new_cfg) = res {
            if new_cfg.data_dir != old_dir {
                if self.has_session(cx) {
                    self.lock_current_file(window, cx);
                }
                self.files = self.core.read(cx).list_files().unwrap_or_default();
            }
            cx.notify();
        }
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cfg = self.core.read(cx).get_config();
        let weak = cx.entity().downgrade();
        dialogs::open_settings_dialog(window, cx, &cfg, move |update, window, cx| {
            if let Some(view) = weak.upgrade() {
                view.update(cx, |this, cx| this.apply_config_update(update, window, cx));
            }
        });
    }

    fn ensure_gallery_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<GalleryPanel> {
        if self.gallery_view.is_none() {
            let view = cx.new(|cx| {
                GalleryPanel::new(self.core.clone(), self.image_cache.clone(), window, cx)
            });
            let sub = cx.subscribe_in(
                &view,
                window,
                |this, _, event: &GalleryEvent, window, cx| match event {
                    GalleryEvent::InsertDigest(digest) => {
                        let md = format!("![image]({digest})");
                        this.editor.update(cx, |ed, cx| {
                            ed.paste(ClipboardItem::new_string(md), false, cx);
                        });
                        if this.has_session(cx) {
                            let src = this.editor.read(cx).source();
                            let idx = this.passage_index;
                            this.core.update(cx, |core, _cx| {
                                let _ = core.update_passage_content(idx, src);
                            });
                        }
                        this.gallery_visible = false;
                        this.editor.update(cx, |ed, cx| ed.focus(window, cx));
                        cx.notify();
                    }
                    GalleryEvent::ImagesChanged => {
                        rebuild_image_cache(this.core.read(cx), &this.image_cache);
                        this.known_image_count =
                            this.image_cache.read().map(|m| m.len()).unwrap_or(0);
                        let s = this.editor.read(cx).source();
                        this.editor.update(cx, |ed, cx| {
                            let _ = ed.set_source(&s, cx);
                        });
                        cx.notify();
                    }
                    GalleryEvent::Close => {
                        this.gallery_visible = false;
                        cx.notify();
                    }
                },
            );
            self.gallery_sub = Some(sub);
            self.gallery_view = Some(view);
        }
        self.gallery_view.clone().unwrap()
    }

    pub fn toggle_sync_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_overlay_open = !self.sync_overlay_open;
        if self.sync_overlay_open
            && self.sync_engine.is_none()
            && let Err(e) = self.start_sync_listener(window, cx)
        {
            self.sync_status = format!("同步未启动: {e}").into();
        }
        cx.notify();
    }

    pub fn start_sync_for_test_only(&mut self, _cx: &mut Context<Self>) {
        if self.sync_engine.is_none()
            && let Ok(engine) = SyncEngine::start(self.sync_cfg.clone())
        {
            self.sync_cfg.port = engine.tcp_port();
            self.sync_engine = Some(engine);
        }
    }

    pub fn start_sync_listener(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.sync_engine.is_none() {
            let engine = SyncEngine::start(self.sync_cfg.clone())?;
            self.sync_cfg.port = engine.tcp_port();
            self.sync_engine = Some(engine);
            self.sync_status =
                format!("同步已启动（端口 {}，等待附近设备）", self.sync_cfg.port).into();
        }
        self.ensure_sync_poll_task(window, cx);
        cx.notify();
        Ok(())
    }

    fn ensure_sync_poll_task(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.sync_poll_started {
            return;
        }
        self.sync_poll_started = true;
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                let alive = weak
                    .update(cx, |this, cx| {
                        this.collect_sync_events(cx);
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    fn collect_sync_events(&mut self, cx: &mut Context<Self>) {
        loop {
            let ev = self.sync_engine.as_ref().and_then(|e| e.try_recv_event());
            let Some(ev) = ev else { break };
            match ev {
                SyncEvent::PeersChanged(list) => {
                    self.sync_peers = list;
                    cx.notify();
                }
                SyncEvent::Incoming(incoming) => {
                    self.enqueue_incoming_sync(incoming, cx);
                }
                SyncEvent::ReceiveRequest(req) => {
                    if !self.receive_requests.iter().any(|r| r.id == req.id) {
                        self.receive_requests.push_back(req);
                        cx.notify();
                    }
                }
                SyncEvent::ReceiveRequestClosed(id) => {
                    let before = self.receive_requests.len();
                    self.receive_requests.retain(|r| r.id != id);
                    if self.receive_requests.len() != before {
                        cx.notify();
                    }
                }
            }
        }
    }

    fn local_safe_path(&self, bare_name: &str, cx: &App) -> PathBuf {
        PathBuf::from(self.core.read(cx).get_data_dir()).join(format!("{bare_name}.safe"))
    }

    fn existing_local_hash(&self, bare_name: &str, cx: &App) -> Option<String> {
        if validate_filename(bare_name).is_err() {
            return None;
        }
        let path = self.local_safe_path(bare_name, cx);
        let bytes = std::fs::read(path).ok()?;
        Some(sha256_hex(&bytes))
    }

    fn write_local_bytes_atomic(
        &self,
        bare_name: &str,
        bytes: &[u8],
        cx: &App,
    ) -> Result<(), String> {
        validate_filename(bare_name).map_err(|e| e.to_string())?;
        let path = self.local_safe_path(bare_name, cx);
        let tmp = path.with_extension(format!("safe.sync-tmp-{}", std::process::id()));
        std::fs::write(&tmp, bytes).map_err(|e| format!("写入临时文件失败: {e}"))?;
        std::fs::rename(&tmp, &path).map_err(|e| format!("保存文件失败: {e}"))?;
        if let Some(engine) = self.sync_engine.as_ref() {
            let h = safe_writing_core::state::sha256_hex(bytes);
            engine.remember_received_hash(bare_name, &h);
        }
        Ok(())
    }

    fn suggested_unique_name(&self, bare_name: &str, cx: &App) -> String {
        if self.local_safe_path(bare_name, cx).exists() {
            for i in 1..1000 {
                let candidate = format!("{bare_name} ({i})");
                if !self.local_safe_path(&candidate, cx).exists() {
                    return candidate;
                }
            }
        }
        bare_name.to_string()
    }

    pub fn enqueue_incoming_sync(&mut self, incoming: IncomingFile, cx: &mut Context<Self>) {
        let existing_hash = self.existing_local_hash(&incoming.bare_name, cx);
        let (kind, file_hash) = classify_incoming(
            &incoming.bytes,
            incoming.last_sent_hash.as_deref(),
            existing_hash.as_deref(),
        );
        if kind == IncomingKind::BrandNew {
            match self.write_local_bytes_atomic(&incoming.bare_name, &incoming.bytes, cx) {
                Ok(()) => {
                    self.files = self.core.read(cx).list_files().unwrap_or_default();
                    self.status = format!(
                        "已接收新文件《{}》（来自 {}）",
                        incoming.bare_name, incoming.peer_name
                    )
                    .into();
                    self.status_is_error = false;
                }
                Err(e) => {
                    self.status = format!("接收文件保存失败: {e}").into();
                    self.status_is_error = true;
                }
            }
            cx.notify();
            return;
        }

        let identical = file_hash.eq_ignore_ascii_case(existing_hash.as_deref().unwrap_or(""));
        self.sync_incoming_queue.push_back(SyncPendingIncoming {
            incoming,
            kind,
            existing_hash,
            identical,
        });
        self.pop_next_sync_incoming(cx);
        cx.notify();
    }

    fn pop_next_sync_incoming(&mut self, cx: &App) {
        if self.active_sync_incoming.is_some() {
            return;
        }
        if let Some(item) = self.sync_incoming_queue.pop_front() {
            let suggested = self.suggested_unique_name(&item.incoming.bare_name, cx);
            self.pending_sync_rename_set = Some(suggested);
            self.active_sync_incoming = Some(item);
            self.confirm_overwrite_warning = false;
        }
    }

    fn finish_current_sync_incoming(&mut self, cx: &mut Context<Self>) {
        self.active_sync_incoming = None;
        self.confirm_overwrite_warning = false;
        self.pop_next_sync_incoming(cx);
        cx.notify();
    }

    pub fn apply_sync_overwrite_current(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.active_sync_incoming.clone() else {
            return;
        };
        let target = item.incoming.bare_name.clone();
        match self.write_local_bytes_atomic(&target, &item.incoming.bytes, cx) {
            Ok(()) => {
                self.files = self.core.read(cx).list_files().unwrap_or_default();
                // If currently open session is the overwritten file, reload or lock cleanly.
                let current_open = self.core.read(cx).get_current_file().unwrap_or_default();
                if self.has_session(cx) && current_open == target {
                    let pw = self
                        .core
                        .read(cx)
                        .current_session
                        .as_ref()
                        .map(|s| s.password.clone());
                    let reloaded = pw.map(|p| {
                        self.core.update(cx, |core, _| {
                            core.open_and_decrypt(&target, &p)
                                .map_err(|e| e.to_string())
                        })
                    });
                    if matches!(reloaded, Some(Ok(_))) {
                        rebuild_image_cache(self.core.read(cx), &self.image_cache);
                        if !self.is_chat_mode(cx) {
                            let _ = self.load_passage_from_core(0, cx);
                        } else {
                            let _ = self.editor.update(cx, |ed, cx| ed.set_source("", cx));
                        }
                        self.status = format!("已覆盖更新并重新加载当前笔记本《{target}》").into();
                    } else {
                        self.lock_current_file_via_app(cx);
                        self.status =
                            format!("文件《{target}》已被同步覆盖（密码已变），已锁定，请重新解锁")
                                .into();
                    }
                } else {
                    self.status = format!("已覆盖更新《{target}》").into();
                }
                self.status_is_error = false;
            }
            Err(e) => {
                self.status = format!("覆盖失败: {e}").into();
                self.status_is_error = true;
            }
        }
        self.finish_current_sync_incoming(cx);
    }

    fn lock_current_file_via_app(&mut self, cx: &mut Context<Self>) {
        self.core.update(cx, |core, cx| {
            let _ = core.close_file();
            cx.notify();
        });
        self.editor.update(cx, |ed, cx| {
            ed.set_readonly(true, cx);
            let _ = ed.set_source("", cx);
        });
        rebuild_image_cache(self.core.read(cx), &self.image_cache);
        self.known_image_count = 0;
        self.current_passage_id = None;
        self.gallery_visible = false;
        self.editing_chat_message_id = None;
        self.chat_menu_open = None;
        self.pending_chat_input_clear = true;
    }

    pub fn apply_sync_rename_current(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let Some(item) = self.active_sync_incoming.clone() else {
            return Ok(());
        };
        let raw = self.sync_rename_input.read(cx).value().to_string();
        let clean = raw
            .trim()
            .strip_suffix(".safe")
            .unwrap_or(raw.trim())
            .to_string();
        if validate_filename(&clean).is_err() {
            let msg = "文件名无效（不能含 / 或 ..）".to_string();
            self.status = msg.clone().into();
            self.status_is_error = true;
            cx.notify();
            return Err(msg);
        }
        if self.local_safe_path(&clean, cx).exists() {
            let msg = "目标文件名已存在，请换一个名称".to_string();
            self.status = msg.clone().into();
            self.status_is_error = true;
            cx.notify();
            return Err(msg);
        }
        self.write_local_bytes_atomic(&clean, &item.incoming.bytes, cx)?;
        self.files = self.core.read(cx).list_files().unwrap_or_default();
        self.status = format!("已改名保存为《{clean}》").into();
        self.status_is_error = false;
        self.finish_current_sync_incoming(cx);
        Ok(())
    }

    pub fn ignore_current_sync_incoming(&mut self, cx: &mut Context<Self>) {
        self.finish_current_sync_incoming(cx);
    }

    pub fn apply_sync_settings_inputs(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let port_text = self.sync_port_input.read(cx).value().to_string();
        let port: u16 = port_text
            .trim()
            .parse()
            .map_err(|_| "端口需为 1024–65535 之间的整数".to_string())?;
        if !(1024..=65535).contains(&port) {
            return Err("端口需为 1024–65535 之间的整数".to_string());
        }
        let name = self.sync_name_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            return Err("本机名称不能为空".to_string());
        }
        self.sync_cfg.port = port;
        self.sync_cfg.name = name;
        save_sync_settings_file(&self.sync_settings_file_path, &self.sync_cfg)?;

        if self.sync_engine.is_some() {
            self.sync_engine = None; // drops old engine cleanly and frees sockets
            let engine = SyncEngine::start(self.sync_cfg.clone())?;
            self.sync_engine = Some(engine);
            self.sync_status = format!("同步设置已保存并重启监听（端口 {port}）").into();
        } else {
            self.sync_status = "同步设置已保存".into();
        }
        cx.notify();
        Ok(())
    }

    pub fn send_local_file_to_peer(
        &mut self,
        bare_name: &str,
        peer_key: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(peer) = self
            .sync_peers
            .iter()
            .find(|p| p.key() == peer_key)
            .cloned()
        else {
            self.sync_status = "目标设备已离线，请重新选择".into();
            self.status = self.sync_status.clone();
            self.status_is_error = true;
            cx.notify();
            return;
        };
        let Some(engine) = self.sync_engine.as_ref() else {
            self.sync_status = "同步引擎未启动".into();
            self.status = self.sync_status.clone();
            self.status_is_error = true;
            cx.notify();
            return;
        };
        let path = self.local_safe_path(bare_name, cx);
        let Ok(bytes) = std::fs::read(&path) else {
            self.sync_status = format!("读取《{bare_name}》失败").into();
            self.status = self.sync_status.clone();
            self.status_is_error = true;
            cx.notify();
            return;
        };
        let sender = engine.sender();
        let name_for_status = bare_name.to_string();
        let peer_name = peer.name.clone();
        self.sync_status = format!("正在发送《{bare_name}》到 {peer_name}…").into();
        self.status = self.sync_status.clone();
        self.status_is_error = false;
        cx.notify();

        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let name_for_thread = name_for_status.clone();
        std::thread::spawn(move || {
            let _ = done_tx.send(sender.send_file(&peer.ip, peer.port, &name_for_thread, &bytes));
        });

        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
                if let Ok(res) = done_rx.try_recv() {
                    let _ = weak.update(cx, |this, cx| {
                        match &res {
                            Ok(()) => {
                                this.sync_status =
                                    format!("已发送《{name_for_status}》到 {peer_name}").into();
                                this.status_is_error = false;
                            }
                            Err(e) => {
                                this.sync_status =
                                    format!("发送《{name_for_status}》失败: {e}").into();
                                this.status_is_error = true;
                            }
                        }
                        this.status = this.sync_status.clone();
                        cx.notify();
                    });
                    break;
                }
            }
        })
        .detach();
    }

    fn sync_overlay_btn(
        id: &str,
        label: &str,
        bg: gpui::Hsla,
        fg: gpui::Hsla,
        _pal: &theme::Palette,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        let sel = id.to_string();
        div()
            .id(sel.clone())
            .px_3()
            .py_1p5()
            .rounded(px(6.))
            .text_size(px(12.))
            .bg(bg)
            .text_color(fg)
            .cursor_pointer()
            .flex_shrink_0()
            .hover(move |s| s.opacity(0.88))
            .debug_selector(move || sel.clone())
            .child(label.to_string())
            .on_click(on_click)
    }

    fn icon_button(
        id: impl Into<gpui::ElementId>,
        icon_name: &'static str,
        tip: &str,
        active: bool,
        pal: &theme::Palette,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        let tip_owned = tip.to_string();
        div()
            .id(id)
            .w(px(32.))
            .h(px(32.))
            .rounded(px(4.))
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .cursor_pointer()
            .bg(if active {
                pal.accent
            } else {
                gpui::transparent_black()
            })
            .text_color(if active {
                pal.accent_text
            } else {
                pal.text_muted
            })
            .when(!active, |d| {
                d.hover(move |s| s.bg(pal.hover_bg).text_color(pal.text_primary))
            })
            .tooltip(move |window, cx| Tooltip::new(tip_owned.clone()).build(window, cx))
            .on_click(on_click)
            .child(
                Icon::default()
                    .path(format!("icons/{icon_name}.svg"))
                    .with_size(px(17.)),
            )
    }
}

impl Focusable for SafeWritingView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.read(cx).focus_handle(cx)
    }
}

impl Render for SafeWritingView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(t) = self.pending_title_set.take() {
            self.title_input.update(cx, |inp, cx| {
                inp.set_value(t.as_str(), window, cx);
            });
        }
        if let Some(t) = self.pending_sync_rename_set.take() {
            self.sync_rename_input
                .update(cx, |inp, cx| inp.set_value(t.as_str(), window, cx));
        }
        if self.pending_chat_input_clear {
            self.pending_chat_input_clear = false;
            self.chat_input
                .update(cx, |inp, cx| inp.set_value("", window, cx));
        }
        if let Some(t) = self.pending_chat_edit_set.take() {
            self.chat_edit_input
                .update(cx, |inp, cx| inp.set_value(t.as_str(), window, cx));
        }
        if self.pending_chat_scroll_bottom {
            self.pending_chat_scroll_bottom = false;
            self.chat_scroll.scroll_to_bottom();
        }

        let weak = cx.entity().downgrade();
        let pal = theme::palette(cx);
        let config = self.core.read(cx).get_config();
        let session_open = self.has_session(cx);
        let is_chat = session_open && self.is_chat_mode(cx);
        let current_file = self.core.read(cx).get_current_file().unwrap_or_default();
        let dirty = self.is_dirty(cx);
        let font_size = config.font_size.clamp(14.0, 40.0);
        let cache_for_images = self.image_cache.clone();
        let fallback = self.fallback_image.clone();

        let is_fullscreen = window.is_fullscreen();
        let hide_title_bar = cfg!(target_os = "macos") && (window.is_maximized() || is_fullscreen);
        let traffic_light_inset =
            cfg!(target_os = "macos") && !is_fullscreen && window.is_maximized();

        let title_bar = TitleBar::new()
            .on_close_window({
                let weak_close = weak.clone();
                move |_ev, window, cx| {
                    if let Some(view) = weak_close.upgrade() {
                        view.update(cx, |this, cx| this.request_close_window(window, cx));
                    } else {
                        window.remove_window();
                    }
                }
            })
            .child(
                div()
                    .text_xs()
                    .text_color(pal.text_muted)
                    .child("Safe Writing"),
            );

        // Outer app-main card grid (matches Tauri App.svelte `.app-main`).
        let mut main_row = h_resizable("app-main-layout")
            .with_state(&self.resizable_state)
            .on_resize({
                let core_weak = self.core.downgrade();
                move |state_ent, _window, cx| {
                    let sizes = state_ent.read(cx).sizes().clone();
                    let w0 = sizes.first().map(|p| p.as_f32()).unwrap_or(0.0);
                    let w1 = sizes.get(1).map(|p| p.as_f32()).unwrap_or(0.0);
                    if let Some(core_ent) = core_weak.upgrade() {
                        let cur_cfg = core_ent.read(cx).get_config();
                        let changed = (w0 > 0.0 && (cur_cfg.sidebar_width - w0).abs() >= 1.0)
                            || (w1 > 0.0 && (cur_cfg.passage_list_width - w1).abs() >= 1.0);
                        if changed {
                            core_ent.update(cx, |core, _| {
                                let _ = core.update_config_fields(
                                    None,
                                    None,
                                    None,
                                    (w0 > 0.0).then_some(w0),
                                    (w1 > 0.0).then_some(w1),
                                );
                            });
                        }
                    }
                }
            });

        // Panel 0: Sidebar
        main_row = main_row.child(
            resizable_panel()
                .size(px(config.sidebar_width.clamp(150.0, 360.0)))
                .size_range(px(150.0)..px(360.0))
                .fixed()
                .child(self.render_sidebar_card(
                    &weak,
                    &pal,
                    &current_file,
                    dirty,
                    traffic_light_inset,
                    cx,
                )),
        );

        // Panel 1: PassageList
        main_row = main_row.child(
            resizable_panel()
                .visible(session_open && !is_chat)
                .size(px(config.passage_list_width.clamp(120.0, 320.0)))
                .size_range(px(120.0)..px(320.0))
                .fixed()
                .child(self.render_passage_list_card(&weak, &pal, cx)),
        );

        // Panel 2: Center editor-area
        main_row = main_row.child(resizable_panel().size(px(480.)).child(if is_chat {
            self.render_chat_card(&weak, &pal, font_size, cx)
        } else if session_open {
            self.render_center_editor(
                &weak,
                &pal,
                window,
                cx,
                font_size,
                cache_for_images,
                fallback,
            )
        } else {
            div()
                .size_full()
                .rounded(px(12.))
                .bg(pal.bg_card)
                .flex()
                .items_center()
                .justify_center()
                .text_color(pal.text_muted)
                .text_size(px(16.))
                .child("Select a file to begin")
                .into_any_element()
        }));

        let root = div()
            .id("safe-writing-root")
            .key_context("SafeWriting")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(pal.bg_primary)
            .text_color(pal.text_primary)
            .font_family(SharedString::from(theme::FONT_FAMILY))
            .text_size(px(14.))
            .on_action({
                let weak = weak.clone();
                move |_: &SaveDocument, _window, cx| {
                    if let Some(view) = weak.upgrade() {
                        view.update(cx, |this, cx| {
                            let _ = this.save(cx);
                        });
                    }
                }
            })
            .on_action({
                let weak = weak.clone();
                move |_: &LockOrCloseFile, window, cx| {
                    if let Some(view) = weak.upgrade() {
                        view.update(cx, |this, cx| this.lock_shortcut(window, cx));
                    }
                }
            });
        let root = if hide_title_bar {
            root
        } else {
            root.child(title_bar)
        }
        .child(div().w_full().flex_1().min_h_0().p(px(6.)).child(main_row));

        let root = if self.status.is_empty() {
            root
        } else {
            let toast_color = if self.status_is_error {
                pal.danger
            } else {
                pal.success
            };
            root.child(
                div()
                    .id("status-toast")
                    .debug_selector(|| "status-toast".to_string())
                    .absolute()
                    .right(px(12.))
                    .bottom(px(12.))
                    .max_w(px(460.))
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .bg(pal.bg_modal)
                    .border_1()
                    .border_color(toast_color)
                    .text_color(toast_color)
                    .text_size(px(13.))
                    .cursor_pointer()
                    .child(self.status.clone())
                    .on_click({
                        let w = weak.clone();
                        move |_ev, _window, cx| {
                            if let Some(view) = w.upgrade() {
                                view.update(cx, |this, cx| {
                                    this.status = SharedString::default();
                                    cx.notify();
                                });
                            }
                        }
                    }),
            )
        };

        let root = if self.sync_overlay_open {
            root.child(self.render_sync_overlay(&weak, &pal, cx))
        } else {
            root
        };
        let root = if self.file_action_menu_target.is_some() {
            root.child(self.render_file_action_modal(&weak, &pal, cx))
        } else {
            root
        };
        let root = if self.send_device_picker_target.is_some() {
            root.child(self.render_send_device_picker_modal(&weak, &pal, cx))
        } else {
            root
        };
        let root = if self.active_sync_incoming.is_some() {
            root.child(self.render_sync_incoming_overlay(&weak, &pal, cx))
        } else {
            root
        };
        let root = if self.confirm_overwrite_warning {
            root.child(self.render_sync_overwrite_warning(&weak, &pal, cx))
        } else {
            root
        };
        let root = if self.import_passages_open {
            root.child(self.render_import_passages_modal(&weak, &pal))
        } else {
            root
        };
        let root = if !self.receive_requests.is_empty() {
            root.child(self.render_receive_request_modal(&weak, &pal))
        } else {
            root
        };
        if self.chat_menu_open.is_some() {
            root.child(self.render_chat_context_menu(&weak, &pal, window))
        } else {
            root
        }
    }
}

impl SafeWritingView {
    fn render_chat_context_menu(
        &self,
        weak: &WeakEntity<SafeWritingView>,
        pal: &theme::Palette,
        window: &Window,
    ) -> gpui::AnyElement {
        let Some(mid) = self.chat_menu_open else {
            return div().into_any_element();
        };
        let vw = window.viewport_size().width.as_f32();
        let vh = window.viewport_size().height.as_f32();
        let x = self
            .chat_menu_pos
            .x
            .as_f32()
            .min((vw - 150.0).max(4.0))
            .max(4.0);
        let y = self
            .chat_menu_pos
            .y
            .as_f32()
            .min((vh - 108.0).max(4.0))
            .max(4.0);

        let w_out = weak.clone();
        let w_edit = weak.clone();
        let w_del = weak.clone();

        div()
            .id("chat-context-menu")
            .debug_selector(|| "chat-context-menu".to_string())
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(140.))
            .rounded(px(6.))
            .bg(pal.bg_modal)
            .border_1()
            .border_color(pal.border_faint)
            .p_1()
            .flex()
            .flex_col()
            .gap(px(2.))
            .shadow_lg()
            .occlude()
            .on_mouse_down_out(move |_ev, _window, cx| {
                if let Some(view) = w_out.upgrade() {
                    view.update(cx, |this, cx| {
                        if this.chat_menu_open.is_some() {
                            this.chat_menu_open = None;
                            cx.notify();
                        }
                    });
                }
            })
            .child(
                div()
                    .id("chat-context-edit")
                    .debug_selector(|| "chat-context-edit".to_string())
                    .px_2()
                    .py_1p5()
                    .rounded(px(4.))
                    .text_size(px(13.))
                    .text_color(pal.text_primary)
                    .cursor_pointer()
                    .hover(move |s| s.bg(pal.hover_bg))
                    .child("Edit")
                    .on_click(move |_ev, _window, cx| {
                        cx.stop_propagation();
                        if let Some(view) = w_edit.upgrade() {
                            view.update(cx, |this, cx| {
                                this.start_edit_chat_message(mid, cx);
                            });
                        }
                    }),
            )
            .child(
                div()
                    .id("chat-context-delete")
                    .debug_selector(|| "chat-context-delete".to_string())
                    .px_2()
                    .py_1p5()
                    .rounded(px(4.))
                    .text_size(px(13.))
                    .text_color(pal.danger)
                    .cursor_pointer()
                    .hover(move |s| s.bg(pal.hover_bg))
                    .child("Delete")
                    .on_click(move |_ev, _window, cx| {
                        cx.stop_propagation();
                        if let Some(view) = w_del.upgrade() {
                            view.update(cx, |this, cx| {
                                this.request_delete_chat_message(mid, cx);
                            });
                        }
                    }),
            )
            .into_any_element()
    }

    fn render_sidebar_card(
        &mut self,
        weak: &WeakEntity<SafeWritingView>,
        pal: &theme::Palette,
        current_file: &str,
        _dirty: bool,
        traffic_light_inset: bool,
        _cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let mut file_list = div()
            .id("sidebar-file-list")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.file_scroll)
            .flex()
            .flex_col()
            .px_2()
            .gap(px(2.));

        for f in &self.files {
            let is_current = f == current_file;
            let w = weak.clone();
            let fname = f.clone();
            let fname_for_open = f.clone();
            let w_more = weak.clone();
            let more_sel = format!("file-more-{f}");
            let menu_target_name = f.clone();
            file_list = file_list.child(
                div()
                    .id(format!("file-item-{f}"))
                    .w_full()
                    .px_2()
                    .py_2()
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .bg(if is_current {
                        pal.selected_bg
                    } else {
                        gpui::transparent_black()
                    })
                    .when(!is_current, |d| d.hover(move |s| s.bg(pal.hover_bg)))
                    .child(
                        Icon::default()
                            .path("icons/file-text.svg")
                            .with_size(px(16.))
                            .text_color(if is_current {
                                pal.accent
                            } else {
                                pal.text_muted
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(15.))
                            .text_color(pal.text_primary)
                            .child(f.clone()),
                    )
                    .child(
                        div()
                            .id(format!("file-more-{f}"))
                            .debug_selector(move || more_sel.clone())
                            .w(px(24.))
                            .h(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.))
                            .text_color(pal.text_muted)
                            .cursor_pointer()
                            .child("⋮")
                            .on_click(move |_ev, _window, cx| {
                                cx.stop_propagation();
                                if let Some(view) = w_more.upgrade() {
                                    view.update(cx, |this, cx| {
                                        this.open_file_action_menu(&menu_target_name, cx);
                                    });
                                }
                            }),
                    )
                    .on_click(move |_ev, window, cx| {
                        if let Some(view) = w.upgrade() {
                            view.update(cx, |this, cx| {
                                if fname_for_open
                                    == this.core.read(cx).get_current_file().unwrap_or_default()
                                {
                                    return;
                                }
                                this.with_dirty_guard(
                                    DirtyGuardAction::SwitchFile(fname.clone()),
                                    window,
                                    cx,
                                );
                            });
                        }
                    }),
            );
        }

        if self.files.is_empty() {
            file_list = file_list.child(
                div()
                    .p_3()
                    .text_size(px(14.))
                    .text_color(pal.text_muted)
                    .child("No files"),
            );
        }

        let pal_c = *pal;
        div()
            .size_full()
            .rounded(px(12.))
            .bg(pal.bg_card)
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                h_flex()
                    .gap(px(4.))
                    .p_2()
                    .pb_1()
                    .when(traffic_light_inset, |this| this.pl(px(72.)))
                    .child(Self::icon_button(
                        "sidebar-new-file",
                        "plus",
                        "New File",
                        false,
                        &pal_c,
                        {
                            let w = weak.clone();
                            move |_ev, window, cx| {
                                if let Some(view) = w.upgrade() {
                                    view.update(cx, |this, cx| {
                                        this.prompt_new_notebook_flow(window, cx)
                                    });
                                }
                            }
                        },
                    ))
                    .child(Self::icon_button(
                        "sidebar-refresh",
                        "refresh-cw",
                        "Refresh",
                        false,
                        &pal_c,
                        {
                            let w = weak.clone();
                            move |_ev, _window, cx| {
                                if let Some(view) = w.upgrade() {
                                    view.update(cx, |this, cx| {
                                        if this.is_dirty(cx) {
                                            return;
                                        }
                                        this.files =
                                            this.core.read(cx).list_files().unwrap_or_default();
                                        cx.notify();
                                    });
                                }
                            }
                        },
                    ))
                    .child(Self::icon_button(
                        "sidebar-sync",
                        "share-2",
                        "局域网同步",
                        false,
                        &pal_c,
                        {
                            let w = weak.clone();
                            move |_ev, window, cx| {
                                if let Some(view) = w.upgrade() {
                                    view.update(cx, |this, cx| {
                                        this.toggle_sync_overlay(window, cx)
                                    });
                                }
                            }
                        },
                    )),
            )
            .child(file_list)
            .child(
                h_flex()
                    .p_2()
                    .gap(px(4.))
                    .child(Self::icon_button(
                        "sidebar-settings",
                        "settings",
                        "Settings",
                        false,
                        &pal_c,
                        {
                            let w = weak.clone();
                            move |_ev, window, cx| {
                                if let Some(view) = w.upgrade() {
                                    view.update(cx, |this, cx| this.open_settings(window, cx));
                                }
                            }
                        },
                    ))
                    .child(Self::icon_button(
                        "sidebar-theme-toggle",
                        if theme::is_dark_theme(&self.core.read(_cx).get_config().theme) {
                            "sun"
                        } else {
                            "moon"
                        },
                        "Toggle theme",
                        false,
                        &pal_c,
                        {
                            let w = weak.clone();
                            move |_ev, _window, cx| {
                                if let Some(view) = w.upgrade() {
                                    view.update(cx, |this, cx| this.toggle_theme(cx));
                                }
                            }
                        },
                    )),
            )
            .into_any_element()
    }

    fn render_passage_list_card(
        &mut self,
        weak: &WeakEntity<SafeWritingView>,
        pal: &theme::Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        if !cx.has_active_drag() {
            self.drag_insert_slot = None;
        }
        let passages = self.core.read(cx).get_passages().unwrap_or_default();
        let num_images = self.core.read(cx).images().map(|i| i.len()).unwrap_or(0);
        let dirty = self.is_dirty(cx);
        let has_regular = !passages.is_empty();
        let num_passages = passages.len();
        let list_bounds: std::rc::Rc<std::cell::RefCell<Option<gpui::Bounds<gpui::Pixels>>>> =
            std::rc::Rc::new(std::cell::RefCell::new(None));
        let list_bounds_prep = list_bounds.clone();

        let mut list = div()
            .id("passage-list")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.passage_scroll)
            .flex()
            .flex_col()
            .px_2()
            .gap(px(2.));

        for (idx, p) in passages.iter().enumerate() {
            let is_cur = idx == self.passage_index && !self.gallery_visible;
            let menu_open = self.passage_menu_open == Some(idx);
            let w_select = weak.clone();
            let w_menu = weak.clone();
            let w_del = weak.clone();
            let title_text = p.title.clone();
            let drag_title: SharedString = p.title.clone().into();

            let mut row = div()
                .id(format!("passage-row-{idx}"))
                .debug_selector(move || format!("passage-row-{idx}"))
                .relative()
                .w_full()
                .px_2()
                .py_2()
                .rounded(px(4.))
                .flex()
                .items_center()
                .gap_1()
                .bg(if is_cur {
                    pal.selected_bg
                } else {
                    gpui::transparent_black()
                })
                .when(!is_cur, |d| d.hover(move |s| s.bg(pal.hover_bg)))
                .child(
                    div()
                        .id(format!("passage-title-{idx}"))
                        .flex_1()
                        .min_w_0()
                        .text_size(px(15.))
                        .text_color(if is_cur { pal.accent } else { pal.text_primary })
                        .child(title_text)
                        .on_click(move |_ev, _window, cx| {
                            if let Some(view) = w_select.upgrade() {
                                view.update(cx, |this, cx| {
                                    let _ = this.switch_passage(idx, cx);
                                });
                            }
                        }),
                )
                .child(
                    div()
                        .id(format!("passage-more-{idx}"))
                        .debug_selector(move || format!("passage-more-{idx}"))
                        .w(px(22.))
                        .h(px(22.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .text_color(pal.text_muted)
                        .cursor_pointer()
                        .child("⋮")
                        .on_click({
                            let lb_click = list_bounds.clone();
                            move |ev, _window, cx| {
                                cx.stop_propagation();
                                let click_y = ev.position().y;
                                let open_up = if let Some(b) = *lb_click.borrow() {
                                    let below = (b.bottom() - click_y).as_f32();
                                    let above = (click_y - b.top()).as_f32();
                                    below < 80.0 && above > below
                                } else {
                                    false
                                };
                                if let Some(view) = w_menu.upgrade() {
                                    view.update(cx, |this, cx| {
                                        this.passage_menu_open =
                                            if this.passage_menu_open == Some(idx) {
                                                None
                                            } else {
                                                Some(idx)
                                            };
                                        this.passage_menu_open_up =
                                            this.passage_menu_open.is_some() && open_up;
                                        cx.notify();
                                    });
                                }
                            }
                        }),
                );

            if menu_open {
                let mut menu_box = div()
                    .absolute()
                    .right(px(4.))
                    .debug_selector(|| "passage-menu-popup".to_string())
                    .w(px(110.))
                    .rounded(px(6.))
                    .bg(pal.bg_modal)
                    .border_1()
                    .border_color(pal.border_faint)
                    .p_1()
                    .child(
                        div()
                            .id(format!("passage-del-{idx}"))
                            .debug_selector(move || format!("passage-del-{idx}"))
                            .px_2()
                            .py_1p5()
                            .rounded(px(4.))
                            .text_size(px(13.))
                            .text_color(pal.danger)
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.hover_bg))
                            .child("Delete")
                            .on_click(move |_ev, window, cx| {
                                cx.stop_propagation();
                                if let Some(view) = w_del.upgrade() {
                                    view.update(cx, |this, cx| {
                                        this.passage_menu_open = None;
                                        this.remove_passage_at(idx, window, cx);
                                    });
                                }
                            }),
                    );
                menu_box = if self.passage_menu_open_up {
                    menu_box.bottom(px(34.))
                } else {
                    menu_box.top(px(30.))
                };
                row = row.child(menu_box);
            }

            let show_top_line = self.drag_insert_slot == Some(idx);
            let show_bottom_line =
                idx + 1 == num_passages && self.drag_insert_slot == Some(num_passages);
            if show_top_line || show_bottom_line {
                let mut bar = div()
                    .id("passage-drop-indicator")
                    .debug_selector(|| "passage-drop-indicator".to_string())
                    .absolute()
                    .left(px(6.))
                    .right(px(6.))
                    .h(px(3.))
                    .rounded(px(1.5))
                    .bg(pal.accent);
                bar = if show_bottom_line {
                    bar.bottom(px(-2.))
                } else {
                    bar.top(px(-2.))
                };
                row = row.child(bar);
            }

            let weak_drag_move = weak.clone();
            let weak_drag_drop = weak.clone();
            row = row
                .on_drag(
                    PassageDragData {
                        from_index: idx,
                        title: drag_title,
                    },
                    |d: &PassageDragData, _offset, _window, cx| {
                        let t = d.title.clone();
                        cx.new(|_| PassageDragGhost { title: t })
                    },
                )
                .on_drag_move::<PassageDragData>(move |ev, _window, cx| {
                    if !ev.bounds.contains(&ev.event.position) {
                        return;
                    }
                    let top = ev.bounds.origin.y.as_f32();
                    let h = ev.bounds.size.height.as_f32();
                    let y = ev.event.position.y.as_f32();
                    let slot = if y < top + h * 0.5 { idx } else { idx + 1 };
                    if let Some(view) = weak_drag_move.upgrade() {
                        view.update(cx, |this, cx| {
                            if this.drag_insert_slot != Some(slot) {
                                this.drag_insert_slot = Some(slot);
                                cx.notify();
                            }
                        });
                    }
                })
                .on_drop::<PassageDragData>(move |data: &PassageDragData, _window, cx| {
                    if let Some(view) = weak_drag_drop.upgrade() {
                        let from = data.from_index;
                        view.update(cx, |this, cx| {
                            let to = this.drag_insert_slot.unwrap_or(idx);
                            this.move_passage_drag(from, to, cx);
                        });
                    }
                });
            list = list.child(row);
        }

        if has_regular {
            let weak_bottom = weak.clone();
            let weak_bottom_move = weak.clone();
            list = list.child(
                div()
                    .id("passage-drop-bottom")
                    .h(px(12.))
                    .w_full()
                    .on_drag_move::<PassageDragData>(move |ev, _window, cx| {
                        if !ev.bounds.contains(&ev.event.position) {
                            return;
                        }
                        if let Some(view) = weak_bottom_move.upgrade() {
                            view.update(cx, |this, cx| {
                                if this.drag_insert_slot != Some(num_passages) {
                                    this.drag_insert_slot = Some(num_passages);
                                    cx.notify();
                                }
                            });
                        }
                    })
                    .on_drop::<PassageDragData>(move |data: &PassageDragData, _window, cx| {
                        if let Some(view) = weak_bottom.upgrade() {
                            let from = data.from_index;
                            view.update(cx, |this, cx| {
                                let to = this.drag_insert_slot.unwrap_or(num_passages);
                                this.move_passage_drag(from, to, cx);
                            });
                        }
                    }),
            );
        } else {
            list = list.child(
                div().py_3().flex().justify_center().child(
                    Button::new("create-first-passage")
                        .ghost()
                        .xsmall()
                        .label("Create first passage")
                        .on_click({
                            let w = weak.clone();
                            move |_ev, _window, cx| {
                                if let Some(view) = w.upgrade() {
                                    view.update(cx, |this, cx| this.add_timestamp_passage(cx));
                                }
                            }
                        }),
                ),
            );
        }

        let pal_c = *pal;
        let gal_selected = self.gallery_visible;

        div()
            .size_full()
            .rounded(px(12.))
            .bg(pal.bg_card)
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_children_prepainted(move |children, _window, _cx| {
                *list_bounds_prep.borrow_mut() = children.get(1).copied();
            })
            .child(
                h_flex()
                    .p_2()
                    .pb_1()
                    .items_center()
                    .gap_1()
                    .child(Self::icon_button(
                        "passage-add",
                        "plus",
                        "Add Passage",
                        false,
                        &pal_c,
                        {
                            let w = weak.clone();
                            move |_ev, _window, cx| {
                                if let Some(view) = w.upgrade() {
                                    view.update(cx, |this, cx| this.add_timestamp_passage(cx));
                                }
                            }
                        },
                    ))
                    .child(
                        Self::icon_button(
                            "passage-import-btn",
                            "import",
                            "导入章节",
                            false,
                            &pal_c,
                            {
                                let w = weak.clone();
                                move |_ev, window, cx| {
                                    if let Some(view) = w.upgrade() {
                                        view.update(cx, |this, cx| {
                                            this.open_import_passages_modal(window, cx);
                                        });
                                    }
                                }
                            },
                        )
                        .debug_selector(|| "passage-import-btn".to_string()),
                    )
                    .child(if dirty {
                        Self::icon_button(
                            "passage-save",
                            "save",
                            if cfg!(target_os = "macos") {
                                "Save (Cmd+S)"
                            } else {
                                "Save (Ctrl+S)"
                            },
                            false,
                            &pal_c,
                            {
                                let w = weak.clone();
                                move |_ev, _window, cx| {
                                    if let Some(view) = w.upgrade() {
                                        view.update(cx, |this, cx| {
                                            let _ = this.save(cx);
                                        });
                                    }
                                }
                            },
                        )
                    } else {
                        Self::icon_button(
                            "passage-lock",
                            "lock",
                            if cfg!(target_os = "macos") {
                                "Lock (Cmd+L)"
                            } else {
                                "Lock (Ctrl+L)"
                            },
                            false,
                            &pal_c,
                            {
                                let w = weak.clone();
                                move |_ev, window, cx| {
                                    if let Some(view) = w.upgrade() {
                                        view.update(cx, |this, cx| {
                                            this.lock_current_file(window, cx)
                                        });
                                    }
                                }
                            },
                        )
                    })
                    .child(if dirty {
                        div()
                            .text_size(px(11.))
                            .text_color(pal.danger)
                            .child("dirty")
                    } else {
                        div()
                    }),
            )
            .child(list)
            .when(num_images > 0, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .px_2()
                        .pb_2()
                        .gap(px(2.))
                        .child(div().h(px(1.)).bg(pal.border_faint).my_1())
                        .child(system_row(
                            "system-gallery",
                            "image",
                            "Image Gallery",
                            gal_selected,
                            &pal_c,
                            {
                                let w = weak.clone();
                                move |_ev, _window, cx| {
                                    if let Some(view) = w.upgrade() {
                                        view.update(cx, |this, cx| this.open_gallery_view(cx));
                                    }
                                }
                            },
                        )),
                )
            })
            .into_any_element()
    }

    pub fn open_import_passages_modal(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_session(cx) || self.core.read(cx).get_file_mode() != FileMode::Article {
            return;
        }
        let current = self.core.read(cx).get_current_file().unwrap_or_default();
        let candidates = self
            .core
            .read(cx)
            .list_files()
            .unwrap_or_default()
            .into_iter()
            .filter(|f| f != &current)
            .collect();
        self.import_candidates = candidates;
        self.import_source_file = None;
        self.import_source_plaintext = None;
        self.import_selected.clear();
        self.import_error = None;
        self.import_step = ImportPassagesStep::ChooseFile;
        self.import_list_scroll.set_offset(point(px(0.), px(0.)));
        self.passage_menu_open = None;
        self.import_passages_open = true;
        cx.notify();
    }

    pub fn close_import_passages_modal(&mut self, cx: &mut Context<Self>) {
        self.import_passages_open = false;
        self.import_source_plaintext = None;
        self.import_error = None;
        cx.notify();
    }

    fn clear_import_password_field(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.import_password_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
    }

    pub fn choose_import_source_file(
        &mut self,
        filename: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.import_candidates.iter().any(|f| f == filename) {
            return;
        }
        self.import_source_file = Some(filename.to_string());
        self.import_step = ImportPassagesStep::EnterPassword;
        self.import_error = None;
        self.import_source_plaintext = None;
        self.import_selected.clear();
        self.import_list_scroll.set_offset(point(px(0.), px(0.)));
        self.clear_import_password_field(window, cx);
        let fh = gpui::Focusable::focus_handle(&self.import_password_input, cx);
        window.focus(&fh, cx);
        cx.notify();
    }

    pub fn submit_import_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.import_passages_open || self.import_step != ImportPassagesStep::EnterPassword {
            return;
        }
        let Some(fname) = self.import_source_file.clone() else {
            return;
        };
        let pw = self.import_password_input.read(cx).value().to_string();
        let opened = self.core.read(cx).open_file(&fname);
        let ciphertext = match opened {
            Ok(o)
                if !o.is_new
                    && o.ciphertext
                        .as_deref()
                        .map(str::trim)
                        .is_some_and(|s| !s.is_empty()) =>
            {
                o.ciphertext.unwrap_or_default()
            }
            Ok(_) => {
                self.import_error = Some("该文件为空文件，没有可导入的章节".to_string());
                cx.notify();
                return;
            }
            Err(e) => {
                self.import_error = Some(format!("读取文件失败: {e}"));
                cx.notify();
                return;
            }
        };

        match PlainText::decrypt(&pw, &ciphertext) {
            Ok(pt) if pt.mode != FileMode::Article => {
                self.import_error = Some("该文件不是文章模式，没有文章章节可导入".to_string());
            }
            Ok(pt) if pt.passages().is_empty() => {
                self.import_error = Some("该文件没有可导入的章节".to_string());
            }
            Ok(pt) => {
                let n = pt.passages().len();
                self.import_selected = vec![true; n];
                self.import_source_plaintext = Some(pt);
                self.import_step = ImportPassagesStep::SelectPassages;
                self.import_error = None;
                self.import_list_scroll.set_offset(point(px(0.), px(0.)));
                self.clear_import_password_field(window, cx);
            }
            Err(e) => {
                self.import_error = Some(import_decrypt_error_message(&e));
            }
        }
        cx.notify();
    }

    pub fn import_back_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.import_error = None;
        self.import_source_plaintext = None;
        self.import_selected.clear();
        self.import_list_scroll.set_offset(point(px(0.), px(0.)));
        self.clear_import_password_field(window, cx);
        match self.import_step {
            ImportPassagesStep::EnterPassword => {
                self.import_step = ImportPassagesStep::ChooseFile;
                self.import_source_file = None;
            }
            ImportPassagesStep::SelectPassages => {
                self.import_step = ImportPassagesStep::EnterPassword;
                let fh = gpui::Focusable::focus_handle(&self.import_password_input, cx);
                window.focus(&fh, cx);
            }
            ImportPassagesStep::ChooseFile => {}
        }
        cx.notify();
    }

    pub fn set_all_import_selected(&mut self, selected: bool, cx: &mut Context<Self>) {
        self.import_selected.fill(selected);
        cx.notify();
    }

    pub fn toggle_import_passage(&mut self, idx: usize, cx: &mut Context<Self>) {
        if let Some(slot) = self.import_selected.get_mut(idx) {
            *slot = !*slot;
        }
        cx.notify();
    }

    pub fn confirm_import_passages(&mut self, cx: &mut Context<Self>) {
        if !self.import_passages_open || self.import_step != ImportPassagesStep::SelectPassages {
            return;
        }
        if !self.has_session(cx) || self.core.read(cx).get_file_mode() != FileMode::Article {
            self.close_import_passages_modal(cx);
            return;
        }
        let selected_indices: Vec<usize> = self
            .import_selected
            .iter()
            .enumerate()
            .filter_map(|(i, &sel)| if sel { Some(i) } else { None })
            .collect();
        if selected_indices.is_empty() {
            return;
        }
        let Some(pt) = self.import_source_plaintext.as_ref() else {
            return;
        };
        let result = self.core.update(cx, |core, _cx| {
            core.import_passages_after_current(pt, &selected_indices)
        });
        match result {
            Ok(count) => {
                let src_name = self.import_source_file.clone().unwrap_or_default();
                self.gallery_visible = false;
                self.close_import_passages_modal(cx);
                self.status = format!("已从《{src_name}》导入 {count} 个章节").into();
                self.status_is_error = false;
            }
            Err(e) => {
                self.import_error = Some(format!("导入章节失败: {e}"));
            }
        }
        cx.notify();
    }

    fn render_import_passages_modal(
        &self,
        weak: &WeakEntity<SafeWritingView>,
        pal: &theme::Palette,
    ) -> gpui::AnyElement {
        let body: gpui::AnyElement = match self.import_step {
            ImportPassagesStep::ChooseFile => {
                let mut list = div()
                    .id("import-file-list")
                    .debug_selector(|| "import-file-list".to_string())
                    .max_h(px(340.))
                    .w_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.import_list_scroll)
                    .flex()
                    .flex_col()
                    .gap(px(6.));
                if self.import_candidates.is_empty() {
                    list = list.child(
                        div()
                            .py_4()
                            .text_size(px(13.))
                            .text_color(pal.text_muted)
                            .child("没有其他可导入的 Safe 文件"),
                    );
                }
                for (i, f) in self.import_candidates.iter().enumerate() {
                    let fname = f.clone();
                    let fname_click = f.clone();
                    let w = weak.clone();
                    list = list.child(
                        div()
                            .id(format!("import-file-item-{i}"))
                            .debug_selector(move || format!("import-file-item-{i}"))
                            .w_full()
                            .px_3()
                            .py_2()
                            .rounded(px(6.))
                            .bg(pal.bg_card)
                            .border_1()
                            .border_color(pal.border_faint)
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.hover_bg))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .text_color(pal.text_primary)
                                    .child(fname),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(pal.text_muted)
                                    .child("选择"),
                            )
                            .on_click(move |_ev, window, cx| {
                                if let Some(v) = w.upgrade() {
                                    v.update(cx, |this, cx| {
                                        this.choose_import_source_file(&fname_click, window, cx)
                                    });
                                }
                            }),
                    );
                }
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(pal.text_muted)
                            .child("选择要导入章节的 Safe 文件（当前文件已排除）"),
                    )
                    .child(list)
                    .into_any_element()
            }
            ImportPassagesStep::EnterPassword => {
                let fname = self.import_source_file.clone().unwrap_or_default();
                let mut col = div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(pal.text_primary)
                            .child(format!("输入《{fname}》的密码")),
                    )
                    .child(
                        div()
                            .w_full()
                            .debug_selector(|| "import-password-field".to_string())
                            .child(
                                Input::new(&self.import_password_input)
                                    .w_full()
                                    .mask_toggle(),
                            ),
                    );
                if let Some(err) = self.import_error.clone() {
                    col = col.child(
                        div()
                            .id("import-error-text")
                            .debug_selector(|| "import-error-text".to_string())
                            .text_size(px(12.))
                            .text_color(pal.danger)
                            .child(err),
                    );
                }
                col.child(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child(Self::sync_overlay_btn(
                            "import-back-btn",
                            "上一步",
                            pal.hover_bg,
                            pal.text_primary,
                            pal,
                            {
                                let w = weak.clone();
                                move |_ev, window, cx| {
                                    if let Some(v) = w.upgrade() {
                                        v.update(cx, |this, cx| this.import_back_step(window, cx));
                                    }
                                }
                            },
                        ))
                        .child(Self::sync_overlay_btn(
                            "import-cancel-btn",
                            "取消",
                            pal.hover_bg,
                            pal.text_primary,
                            pal,
                            {
                                let w = weak.clone();
                                move |_ev, _window, cx| {
                                    if let Some(v) = w.upgrade() {
                                        v.update(cx, |this, cx| {
                                            this.close_import_passages_modal(cx)
                                        });
                                    }
                                }
                            },
                        ))
                        .child(Self::sync_overlay_btn(
                            "import-password-submit-btn",
                            "确认密码",
                            pal.accent,
                            pal.accent_text,
                            pal,
                            {
                                let w = weak.clone();
                                move |_ev, window, cx| {
                                    if let Some(v) = w.upgrade() {
                                        v.update(cx, |this, cx| {
                                            this.submit_import_password(window, cx)
                                        });
                                    }
                                }
                            },
                        )),
                )
                .into_any_element()
            }
            ImportPassagesStep::SelectPassages => {
                let empty_passages = Vec::new();
                let passages = self
                    .import_source_plaintext
                    .as_ref()
                    .map(|pt| pt.passages())
                    .unwrap_or(&empty_passages);
                let selected_count = self.import_selected.iter().filter(|&&s| s).count();
                let mut list = div()
                    .id("import-passage-list")
                    .debug_selector(|| "import-passage-list".to_string())
                    .max_h(px(320.))
                    .w_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.import_list_scroll)
                    .flex()
                    .flex_col()
                    .gap(px(4.));
                for (i, p) in passages.iter().enumerate() {
                    let checked = self.import_selected.get(i).copied().unwrap_or(false);
                    let w_item = weak.clone();
                    list = list.child(
                        div()
                            .id(format!("import-passage-item-{i}"))
                            .debug_selector(move || format!("import-passage-item-{i}"))
                            .w_full()
                            .px_3()
                            .py_2()
                            .rounded(px(6.))
                            .bg(pal.bg_card)
                            .border_1()
                            .border_color(pal.border_faint)
                            .cursor_pointer()
                            .hover(move |s| s.bg(pal.hover_bg))
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(18.))
                                    .h(px(18.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(if checked { pal.accent } else { pal.text_muted })
                                    .bg(if checked { pal.accent } else { pal.bg_card })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(12.))
                                    .text_color(pal.accent_text)
                                    .when(checked, |d| d.child("✓")),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(13.))
                                    .text_color(pal.text_primary)
                                    .child(if p.title.is_empty() {
                                        format!("章节 {}", i + 1)
                                    } else {
                                        p.title.clone()
                                    }),
                            )
                            .on_click(move |_ev, _window, cx| {
                                if let Some(v) = w_item.upgrade() {
                                    v.update(cx, |this, cx| {
                                        this.toggle_import_passage(i, cx);
                                    });
                                }
                            }),
                    );
                }
                let mut col = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap_2()
                            .child(Self::sync_overlay_btn(
                                "import-select-all-btn",
                                "全选",
                                pal.hover_bg,
                                pal.text_primary,
                                pal,
                                {
                                    let w = weak.clone();
                                    move |_ev, _window, cx| {
                                        if let Some(v) = w.upgrade() {
                                            v.update(cx, |this, cx| {
                                                this.set_all_import_selected(true, cx)
                                            });
                                        }
                                    }
                                },
                            ))
                            .child(Self::sync_overlay_btn(
                                "import-select-none-btn",
                                "全不选",
                                pal.hover_bg,
                                pal.text_primary,
                                pal,
                                {
                                    let w = weak.clone();
                                    move |_ev, _window, cx| {
                                        if let Some(v) = w.upgrade() {
                                            v.update(cx, |this, cx| {
                                                this.set_all_import_selected(false, cx)
                                            });
                                        }
                                    }
                                },
                            ))
                            .child(div().text_size(px(12.)).text_color(pal.text_muted).child(
                                format!(
                                    "共 {} 章，已选 {selected_count} 章（插入到当前章节后面）",
                                    passages.len()
                                ),
                            )),
                    )
                    .child(list);
                if let Some(err) = self.import_error.clone() {
                    col = col.child(
                        div()
                            .id("import-error-text")
                            .debug_selector(|| "import-error-text".to_string())
                            .text_size(px(12.))
                            .text_color(pal.danger)
                            .child(err),
                    );
                }
                col.child(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child(Self::sync_overlay_btn(
                            "import-back-btn",
                            "上一步",
                            pal.hover_bg,
                            pal.text_primary,
                            pal,
                            {
                                let w = weak.clone();
                                move |_ev, window, cx| {
                                    if let Some(v) = w.upgrade() {
                                        v.update(cx, |this, cx| this.import_back_step(window, cx));
                                    }
                                }
                            },
                        ))
                        .child(Self::sync_overlay_btn(
                            "import-cancel-btn",
                            "取消",
                            pal.hover_bg,
                            pal.text_primary,
                            pal,
                            {
                                let w = weak.clone();
                                move |_ev, _window, cx| {
                                    if let Some(v) = w.upgrade() {
                                        v.update(cx, |this, cx| {
                                            this.close_import_passages_modal(cx)
                                        });
                                    }
                                }
                            },
                        ))
                        .child(Self::sync_overlay_btn(
                            "import-confirm-btn",
                            "导入所选章节",
                            if selected_count > 0 {
                                pal.accent
                            } else {
                                pal.hover_bg
                            },
                            if selected_count > 0 {
                                pal.accent_text
                            } else {
                                pal.text_muted
                            },
                            pal,
                            {
                                let w = weak.clone();
                                move |_ev, _window, cx| {
                                    if let Some(v) = w.upgrade() {
                                        v.update(cx, |this, cx| this.confirm_import_passages(cx));
                                    }
                                }
                            },
                        )),
                )
                .into_any_element()
            }
        };

        div()
            .id("import-passages-backdrop")
            .debug_selector(|| "import-passages-backdrop".to_string())
            .absolute()
            .inset_0()
            .occlude()
            .bg(gpui::rgba(0x00000088))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(600.))
                    .max_w(px(680.))
                    .rounded(px(12.))
                    .bg(pal.bg_modal)
                    .border_1()
                    .border_color(pal.border_faint)
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(div().text_base().child("从其他文件导入章节"))
                            .child(Self::sync_overlay_btn(
                                "import-modal-close-btn",
                                "关闭",
                                pal.hover_bg,
                                pal.text_primary,
                                pal,
                                {
                                    let w = weak.clone();
                                    move |_ev, _window, cx| {
                                        if let Some(v) = w.upgrade() {
                                            v.update(cx, |this, cx| {
                                                this.close_import_passages_modal(cx)
                                            });
                                        }
                                    }
                                },
                            )),
                    )
                    .child(body),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_center_editor(
        &mut self,
        weak: &WeakEntity<SafeWritingView>,
        pal: &theme::Palette,
        _window: &mut Window,
        cx: &mut Context<Self>,
        font_size: f32,
        cache_for_images: ImageCache,
        fallback: Arc<gpui::Image>,
    ) -> gpui::AnyElement {
        if self.gallery_visible {
            let gallery = self.ensure_gallery_view(_window, cx);
            return div()
                .size_full()
                .rounded(px(12.))
                .bg(pal.bg_card)
                .overflow_hidden()
                .p_3()
                .child(gallery)
                .into_any_element();
        }

        let weak_drop = weak.clone();
        div()
            .size_full()
            .rounded(px(12.))
            .bg(pal.bg_card)
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("editor-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .on_drop::<ExternalPaths>(move |paths, window, cx| {
                        if let Some(view) = weak_drop.upgrade() {
                            view.update(cx, |this, cx| {
                                this.handle_external_paths(paths, window, cx);
                            });
                        }
                    })
                    .child(
                        div()
                            .w_full()
                            .max_w(px(800.))
                            .mx_auto()
                            .p(px(16.))
                            .flex()
                            .flex_col()
                            .child(
                                div().w_full().mb_3().child(
                                    Input::new(&self.title_input)
                                        .appearance(false)
                                        .bordered(false)
                                        .w_full()
                                        .h(px(48.))
                                        .py_0()
                                        .line_height(px(40.))
                                        .text_size(px(26.))
                                        .text_color(pal.text_primary),
                                ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .font_family(SharedString::from(theme::FONT_FAMILY))
                                    .text_size(px(font_size))
                                    .child(
                                        BlockEditor::new(&self.editor)
                                            .min_h(px(420.))
                                            .p_2()
                                            .image_source(move |uri| {
                                                let raw = uri.to_string();
                                                resolve_cached_image(
                                                    &cache_for_images,
                                                    &fallback,
                                                    &raw,
                                                )
                                            }),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }
}

impl SafeWritingView {
    fn render_chat_card(
        &mut self,
        weak: &WeakEntity<SafeWritingView>,
        pal: &theme::Palette,
        font_size: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let messages = self.chat_messages(cx);
        let dirty = self.is_dirty(cx);
        let current_file = self.core.read(cx).get_current_file().unwrap_or_default();
        let editing_id = self.editing_chat_message_id;
        let confirm_del_id = self.confirm_delete_chat_id;

        let mut list_inner = div()
            .w_full()
            .max_w(px(820.))
            .mx_auto()
            .flex()
            .flex_col()
            .gap(px(12.));

        if messages.is_empty() {
            list_inner = list_inner.child(
                div()
                    .w_full()
                    .py_8()
                    .flex()
                    .justify_center()
                    .text_color(pal.text_muted)
                    .text_size(px(15.))
                    .child("No messages yet. Write below and press Enter to send."),
            );
        }

        for msg in &messages {
            let mid = msg.id;
            let ts_label = Self::format_chat_timestamp(msg.timestamp);
            let mut card = div()
                .id(format!("chat-card-{mid}"))
                .w_full()
                .rounded(px(8.))
                .px_4()
                .py_3()
                .bg(pal.bg_primary)
                .flex()
                .flex_col()
                .gap_2();

            card = card
                .debug_selector(move || format!("chat-card-{mid}"))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(pal.text_muted)
                        .child(ts_label),
                )
                .on_mouse_down(gpui::MouseButton::Right, {
                    let w_ctx = weak.clone();
                    move |ev: &gpui::MouseDownEvent, _window, cx| {
                        cx.stop_propagation();
                        let pos = ev.position;
                        if let Some(view) = w_ctx.upgrade() {
                            view.update(cx, |this, cx| {
                                this.chat_menu_open = Some(mid);
                                this.chat_menu_pos = pos;
                                this.passage_menu_open = None;
                                cx.notify();
                            });
                        }
                    }
                });

            if editing_id == Some(mid) {
                card = card
                    .child(
                        div()
                            .debug_selector(move || "chat-edit-box".to_string())
                            .w_full()
                            .font_family(SharedString::from(theme::FONT_FAMILY))
                            .text_size(px(font_size))
                            .line_height(px(font_size * 1.5))
                            .text_color(pal.text_primary)
                            .child(
                                Textarea::new(&self.chat_edit_input)
                                    .w_full()
                                    .text_size(px(font_size))
                                    .line_height(px(font_size * 1.5)),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .justify_end()
                            .child(
                                div()
                                    .id(format!("chat-cancel-edit-{mid}"))
                                    .px_3()
                                    .py_1()
                                    .rounded(px(5.))
                                    .text_size(px(12.))
                                    .bg(theme::colors(cx).secondary)
                                    .text_color(pal.text_primary)
                                    .cursor_pointer()
                                    .child("Cancel")
                                    .on_click({
                                        let w = weak.clone();
                                        move |_ev, _window, cx| {
                                            if let Some(view) = w.upgrade() {
                                                view.update(cx, |this, cx| {
                                                    this.cancel_edit_chat_message(cx)
                                                });
                                            }
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .id(format!("chat-save-edit-{mid}"))
                                    .debug_selector(move || "chat-save-edit".to_string())
                                    .px_3()
                                    .py_1()
                                    .rounded(px(5.))
                                    .text_size(px(12.))
                                    .bg(pal.accent)
                                    .text_color(pal.accent_text)
                                    .cursor_pointer()
                                    .child("Save")
                                    .on_click({
                                        let w = weak.clone();
                                        move |_ev, _window, cx| {
                                            if let Some(view) = w.upgrade() {
                                                view.update(cx, |this, cx| {
                                                    let _ = this.save_chat_message_edit(mid, cx);
                                                });
                                            }
                                        }
                                    }),
                            ),
                    );
            } else {
                let md_id = format!("chat-md-{mid}");
                card = card.child(
                    div()
                        .w_full()
                        .debug_selector(move || format!("chat-md-rendered-{mid}"))
                        .font_family(SharedString::from(theme::FONT_FAMILY))
                        .text_size(px(font_size))
                        .text_color(pal.text_primary)
                        .child(TextView::markdown(md_id, msg.content.clone()).selectable(true)),
                );

                if confirm_del_id == Some(mid) {
                    card = card.child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(pal.danger)
                                    .child("Delete this message?"),
                            )
                            .child(
                                div()
                                    .id(format!("chat-cancel-del-{mid}"))
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(4.))
                                    .text_size(px(12.))
                                    .bg(theme::colors(cx).secondary)
                                    .text_color(pal.text_primary)
                                    .cursor_pointer()
                                    .child("Cancel")
                                    .on_click({
                                        let w = weak.clone();
                                        move |_ev, _window, cx| {
                                            if let Some(view) = w.upgrade() {
                                                view.update(cx, |this, cx| {
                                                    this.cancel_delete_chat_message(cx)
                                                });
                                            }
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .id(format!("chat-confirm-del-{mid}"))
                                    .debug_selector(|| "chat-confirm-delete".to_string())
                                    .px_2()
                                    .py_0p5()
                                    .rounded(px(4.))
                                    .text_size(px(12.))
                                    .text_color(gpui::white())
                                    .bg(pal.danger)
                                    .cursor_pointer()
                                    .child("Delete")
                                    .on_click({
                                        let w = weak.clone();
                                        move |_ev, _window, cx| {
                                            if let Some(view) = w.upgrade() {
                                                view.update(cx, |this, cx| {
                                                    let _ =
                                                        this.confirm_delete_chat_message(mid, cx);
                                                });
                                            }
                                        }
                                    }),
                            ),
                    );
                }
            }
            list_inner = list_inner.child(card);
        }

        let list_outer = div()
            .id("chat-message-list")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.chat_scroll)
            .p_4()
            .child(list_inner);

        div()
            .size_full()
            .rounded(px(12.))
            .bg(pal.bg_card)
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                h_flex()
                    .w_full()
                    .px_4()
                    .py_2()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(pal.border_faint)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(pal.text_muted)
                                    .child(current_file),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(pal.accent)
                                    .child("Chat"),
                            )
                            .when(dirty, |d| {
                                d.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(pal.danger)
                                        .child("dirty"),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(Self::icon_button(
                                "chat-save-btn",
                                "save",
                                if cfg!(target_os = "macos") {
                                    "Save (Cmd+S)"
                                } else {
                                    "Save (Ctrl+S)"
                                },
                                false,
                                pal,
                                {
                                    let w = weak.clone();
                                    move |_ev, _window, cx| {
                                        if let Some(view) = w.upgrade() {
                                            view.update(cx, |this, cx| {
                                                let _ = this.save(cx);
                                            });
                                        }
                                    }
                                },
                            ))
                            .child(Self::icon_button(
                                "chat-lock-btn",
                                "lock",
                                if cfg!(target_os = "macos") {
                                    "Lock (Cmd+L)"
                                } else {
                                    "Lock (Ctrl+L)"
                                },
                                false,
                                pal,
                                {
                                    let w = weak.clone();
                                    move |_ev, window, cx| {
                                        if let Some(view) = w.upgrade() {
                                            view.update(cx, |this, cx| {
                                                this.lock_shortcut(window, cx)
                                            });
                                        }
                                    }
                                },
                            )),
                    ),
            )
            .child(list_outer)
            .child(
                div()
                    .w_full()
                    .border_t_1()
                    .border_color(pal.border_faint)
                    .p_3()
                    .flex()
                    .items_end()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .debug_selector(|| "chat-input-field".to_string())
                            .font_family(SharedString::from(theme::FONT_FAMILY))
                            .text_size(px(font_size))
                            .line_height(px(font_size * 1.5))
                            .text_color(pal.text_primary)
                            .child(
                                Textarea::new(&self.chat_input)
                                    .w_full()
                                    .text_size(px(font_size))
                                    .line_height(px(font_size * 1.5)),
                            ),
                    )
                    .child(
                        div()
                            .id("chat-send-btn")
                            .debug_selector(|| "chat-send-btn".to_string())
                            .px_4()
                            .py_2()
                            .rounded(px(6.))
                            .text_size(px(13.))
                            .bg(pal.accent)
                            .text_color(pal.accent_text)
                            .cursor_pointer()
                            .child("Send")
                            .on_click({
                                let w = weak.clone();
                                move |_ev, window, cx| {
                                    if let Some(view) = w.upgrade() {
                                        view.update(cx, |this, cx| {
                                            this.send_chat_from_input(window, cx);
                                        });
                                    }
                                }
                            }),
                    ),
            )
            .into_any_element()
    }
}

pub(crate) fn bind_app_shortcuts(cx: &mut gpui::App) {
    let save_key = if cfg!(target_os = "macos") {
        "cmd-s"
    } else {
        "ctrl-s"
    };
    let lock_key = if cfg!(target_os = "macos") {
        "cmd-l"
    } else {
        "ctrl-l"
    };
    cx.bind_keys([
        KeyBinding::new(save_key, SaveDocument, Some("SafeWriting")),
        KeyBinding::new(lock_key, LockOrCloseFile, Some("SafeWriting")),
    ]);
}

fn system_row(
    id: &'static str,
    icon_name: &'static str,
    label: &str,
    selected: bool,
    pal: &theme::Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .w_full()
        .px_2()
        .py_2()
        .rounded(px(4.))
        .flex()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .bg(if selected {
            pal.selected_bg
        } else {
            gpui::transparent_black()
        })
        .when(!selected, |d| d.hover(move |s| s.bg(pal.hover_bg)))
        .child(
            Icon::default()
                .path(format!("icons/{icon_name}.svg"))
                .with_size(px(16.))
                .text_color(if selected { pal.accent } else { pal.text_muted }),
        )
        .child(
            div()
                .flex_1()
                .text_size(px(14.))
                .text_color(if selected {
                    pal.accent
                } else {
                    pal.text_primary
                })
                .child(label.to_string()),
        )
        .on_click(on_click)
}

pub fn run_from_args() -> std::process::ExitCode {
    let mut opts = LaunchOptions::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data-dir" => {
                if let Some(v) = args.next() {
                    opts.data_dir = Some(PathBuf::from(v));
                }
            }
            "--file" => {
                if let Some(v) = args.next() {
                    opts.filename = Some(v);
                }
            }
            "--password" => {
                if let Some(v) = args.next() {
                    opts.password = v;
                }
            }
            "--seed-demo" => opts.seed_demo = true,
            "--smoke-test" => opts.smoke_test = true,
            _ => {}
        }
    }
    if run(opts) {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}

#[cfg(any(target_os = "linux", test))]
fn desktop_exec_arg(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if raw
        .chars()
        .any(|c| c.is_whitespace() || matches!(c, '"' | '`' | '$' | '\\'))
    {
        let mut out = String::from("\"");
        for ch in raw.chars() {
            if matches!(ch, '"' | '`' | '$' | '\\') {
                out.push('\\');
            }
            out.push(ch);
        }
        out.push('"');
        out
    } else {
        raw.into_owned()
    }
}

#[cfg(any(target_os = "linux", test))]
fn write_if_changed(path: &Path, contents: &[u8]) -> std::io::Result<bool> {
    if let Ok(existing) = std::fs::read(path)
        && existing == contents
    {
        return Ok(false);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    std::fs::write(&tmp, contents)?;
    std::fs::rename(&tmp, path)?;
    Ok(true)
}

#[cfg(any(target_os = "linux", test))]
fn install_linux_desktop_entry(
    data_home: &Path,
    exec_path: &Path,
) -> std::io::Result<(PathBuf, bool)> {
    let icon_path = data_home.join("icons/hicolor/512x512/apps/safe-writing.png");
    let icon_bytes: &[u8] = include_bytes!("../assets/icon.png");
    write_if_changed(&icon_path, icon_bytes)?;

    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Safe Writing\nExec={}\nIcon={}\nTerminal=false\nStartupNotify=false\nStartupWMClass=safe-writing\nCategories=Office;Utility;\n",
        desktop_exec_arg(exec_path),
        icon_path.display()
    );
    let desktop_path = data_home.join("applications/safe-writing.desktop");
    let changed = write_if_changed(&desktop_path, entry.as_bytes())?;
    Ok((desktop_path, changed))
}

#[cfg(target_os = "linux")]
fn ensure_linux_dock_icon() {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
    let Some(data_home) = data_home else {
        return;
    };
    if let Ok(exe) = std::env::current_exe()
        && let Err(e) = install_linux_desktop_entry(&data_home, &exe)
    {
        eprintln!("desktop icon install warning: {e}");
    }
}

#[cfg(target_os = "macos")]
fn set_dock_icon() {
    use objc2::{AnyThread as _, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let data = NSData::with_bytes(include_bytes!("../assets/icon.png"));
    if let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) {
        unsafe { NSApplication::sharedApplication(mtm).setApplicationIconImage(Some(&image)) };
    }
}

pub fn run(opts: LaunchOptions) -> bool {
    let ok_flag = Arc::new(AtomicBool::new(!opts.smoke_test));
    let ok_for_app = ok_flag.clone();

    let smoke_dir = if opts.smoke_test {
        Some(
            opts.data_dir
                .clone()
                .unwrap_or_else(|| std::env::temp_dir().join("safe-writing-gpui-smoke")),
        )
    } else {
        opts.data_dir.clone()
    };
    let smoke_file = opts
        .filename
        .clone()
        .unwrap_or_else(|| "smoke-book".to_string());
    let smoke_pw = if opts.password.is_empty() {
        "smoke-pw".to_string()
    } else {
        opts.password.clone()
    };

    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            cx.set_quit_mode(gpui::QuitMode::LastWindowClosed);
            gpui_kit::init(cx);
            #[cfg(target_os = "macos")]
            set_dock_icon();
            #[cfg(target_os = "linux")]
            ensure_linux_dock_icon();
            if let Err(e) = register_app_fonts(cx) {
                eprintln!("font registration warning: {e}");
            }
            theme::apply_theme("dark", cx);
            markdown_editor::init(cx);
            bind_app_shortcuts(cx);

            let mut options = TitleBar::window_options();
            options.window_bounds = Some(WindowBounds::Windowed(Bounds::new(
                point(px(60.), px(60.)),
                size(px(1440.), px(900.)),
            )));
            options.window_min_size = Some(size(px(960.), px(600.)));
            options.app_id = Some("safe-writing".to_string());
            #[cfg(target_os = "linux")]
            if let Ok(img) = image::load_from_memory(include_bytes!("../assets/icon.png")) {
                options.icon = Some(Arc::new(img.to_rgba8()));
            }
            if let Some(tb) = options.titlebar.as_mut() {
                tb.title = Some("Safe Writing".into());
            }

            let dir_for_open = smoke_dir.clone();
            let opts_for_open = opts.clone();
            let smoke_file_c = smoke_file.clone();
            let smoke_pw_c = smoke_pw.clone();

            let win_task = gpui_kit::open_window(options, cx, move |window, cx| {
                let (core, config_path) = if opts_for_open.smoke_test {
                    let (c, _, _) = prepare_session(
                        &dir_for_open.clone().unwrap(),
                        &smoke_file_c,
                        &smoke_pw_c,
                        true,
                    )
                    .expect("prepare smoke session");
                    let cp = dir_for_open.as_ref().unwrap().join("config.toml");
                    (c, cp)
                } else {
                    build_core(dir_for_open.as_deref()).expect("build AppCore")
                };

                let cfg_theme = core.get_config().theme;
                let view = cx.new(|cx| SafeWritingView::new(window, cx, core, config_path));
                theme::apply_theme(&cfg_theme, cx);
                if let Err(e) = view.update(cx, |this, cx| this.start_sync_listener(window, cx)) {
                    eprintln!("sync listener start warning: {e}");
                }
                if let Some(fname) = &opts_for_open.filename
                    && !opts_for_open.smoke_test
                    && !opts_for_open.password.is_empty()
                {
                        let fname_c = fname.clone();
                        let pw_c = opts_for_open.password.clone();
                        view.update(cx, |this, cx| {
                            let exists = this
                                .core
                                .read(cx)
                                .list_files()
                                .map(|f| f.contains(&fname_c))
                                .unwrap_or(false);
                            if !exists {
                                let _ = this.core.read(cx).create_file(&fname_c, &pw_c);
                            }
                            if let Err(e) = this.open_file_with_password(&fname_c, &pw_c, None, cx) {
                                this.status = e.into();
                                this.status_is_error = true;
                                cx.notify();
                            } else if opts_for_open.seed_demo {
                                let png = sample_illustration_png();
                                if let Ok(digest) = this.core.update(cx, |core, _| {
                                    core.insert_image(&png).map_err(|e| e.to_string())
                                }) {
                                    rebuild_image_cache(this.core.read(cx), &this.image_cache);
                                    let md = format!(
                                        "这是用 GPUI WYSIWYG 打开的正文段落。\n\n![示例插图]({digest})\n"
                                    );
                                    let idx = this.passage_index;
                                    this.core.update(cx, |core, _| {
                                        let _ = core.update_passage_content(idx, md);
                                        let _ = core.encrypt_and_save();
                                    });
                                    let _ = this.switch_passage(idx, cx);
                                }
                            }
                        });

                }
                view
            });

            if opts.smoke_test {
                let ok = ok_for_app.clone();
                let password = smoke_pw.clone();
                cx.spawn(async move |cx| {
                    let opened = win_task.await;
                    let view_handle = match opened {
                        Ok((_wh, entity)) => entity,
                        Err(e) => {
                            eprintln!("SMOKE_FAIL: open_window error: {e}");
                            ok.store(false, Ordering::SeqCst);
                            cx.update(|cx| cx.quit());
                            return;
                        }
                    };
                    cx.background_executor()
                        .timer(Duration::from_millis(1200))
                        .await;
                    cx.update(|cx| {
                        view_handle.update(cx, |this, cx| {
                            let item = ClipboardItem {
                                entries: vec![ClipboardEntry::Image(gpui::Image::from_bytes(
                                    gpui::ImageFormat::Png,
                                    distinct_sample_png(),
                                ))],
                            };
                            this.editor.update(cx, |ed, cx| ed.paste(item, false, cx));
                        });
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(900))
                        .await;
                    let result: Result<String, String> = cx.update(|cx| {
                        view_handle.update(cx, |this, cx| {
                            this.save(cx)?;
                            let data_dir = PathBuf::from(this.core.read(cx).get_data_dir());
                            let filename = this
                                .core
                                .read(cx)
                                .get_current_file()
                                .map_err(|e| e.to_string())?;
                            let live_md = this.editor.read(cx).source();
                            let expected_digest_count =
                                this.core.read(cx).images().map_err(|e| e.to_string())?.len();
                            let mut fresh = AppCore::with_config_path(
                                Config {
                                    data_dir: data_dir.to_string_lossy().into_owned(),
                                    ..Default::default()
                                },
                                data_dir.join("config.toml"),
                            );
                            fresh
                                .open_and_decrypt(&filename, &password)
                                .map_err(|e| e.to_string())?;
                            let disk_md = fresh
                                .get_passages()
                                .map_err(|e| e.to_string())?
                                .get(this.passage_index)
                                .map(|p| p.content.clone())
                                .ok_or("passage missing on disk")?;
                            let disk_images =
                                fresh.get_images().map_err(|e| e.to_string())?.len();
                            let has_digest_image = disk_md.contains("![image](");
                            let math_ok = disk_md.contains("$$")
                                && disk_md.contains("\\sum")
                                && !disk_md.contains("\\$");
                            if disk_md != live_md
                                || disk_images != expected_digest_count
                                || !has_digest_image
                                || !math_ok
                            {
                                return Err(format!(
                                    "mismatch md_eq={} imgs={}/{} img_ref={} math={}",
                                    disk_md == live_md,
                                    disk_images,
                                    expected_digest_count,
                                    has_digest_image,
                                    math_ok
                                ));
                            }
                            Ok(format!(
                                "window rendered, image paste persisted ({} images), math preserved, bytes={}",
                                disk_images,
                                disk_md.len()
                            ))
                        })
                    });
                    match result {
                        Ok(msg) => {
                            println!("SMOKE_OK: {msg}");
                            ok.store(true, Ordering::SeqCst);
                        }
                        Err(e) => {
                            eprintln!("SMOKE_FAIL: {e}");
                            ok.store(false, Ordering::SeqCst);
                        }
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                    cx.update(|cx| cx.quit());
                })
                .detach();
            } else {
                win_task.detach_and_log_err(cx);
            }
        });
    ok_flag.load(Ordering::SeqCst)
}

impl SafeWritingView {
    pub fn open_file_action_menu(&mut self, bare_name: &str, cx: &mut Context<Self>) {
        self.file_action_menu_target = Some(bare_name.to_string());
        self.send_device_picker_target = None;
        cx.notify();
    }

    pub fn open_file_send_picker(
        &mut self,
        bare_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.file_action_menu_target = None;
        if self.sync_engine.is_none()
            && let Err(e) = self.start_sync_listener(window, cx)
        {
            self.status = format!("同步服务启动失败: {e}").into();
            self.status_is_error = true;
            cx.notify();
            return;
        }
        if let Some(engine) = self.sync_engine.as_ref() {
            engine.send_beacon_now();
        }
        self.send_device_picker_target = Some(bare_name.to_string());
        cx.notify();
    }

    pub fn randomize_sync_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let nick = safe_writing_core::nickname::random_nickname();
        self.sync_name_input
            .update(cx, |inp, cx| inp.set_value(nick.as_str(), window, cx));
        self.sync_status = format!("已生成随机昵称 {nick}").into();
        cx.notify();
    }

    fn render_file_action_modal(
        &self,
        weak: &WeakEntity<SafeWritingView>,
        pal: &theme::Palette,
        _cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let Some(name) = self.file_action_menu_target.clone() else {
            return div().into_any_element();
        };
        let name_for_send = name.clone();
        let w_send = weak.clone();
        div()
            .id("file-action-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(gpui::rgba(0x00000077))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(420.))
                    .rounded(px(12.))
                    .bg(pal.bg_modal)
                    .border_1()
                    .border_color(pal.border_faint)
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().text_base().child(format!("文件《{name}》")))
                    .child(
                        div()
                            .id("file-action-send-btn")
                            .debug_selector(|| "file-action-send-btn".to_string())
                            .w_full()
                            .px_3()
                            .py_2()
                            .rounded(px(8.))
                            .bg(pal.accent)
                            .text_color(pal.accent_text)
                            .text_size(px(14.))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child("发送文件")
                            .on_click(move |_ev, window, cx| {
                                if let Some(v) = w_send.upgrade() {
                                    let n = name_for_send.clone();
                                    v.update(cx, |this, cx| {
                                        this.open_file_send_picker(&n, window, cx)
                                    });
                                }
                            }),
                    )
                    .child(h_flex().justify_end().child(Self::sync_overlay_btn(
                        "file-action-cancel-btn",
                        "取消",
                        pal.hover_bg,
                        pal.text_primary,
                        pal,
                        {
                            let w = weak.clone();
                            move |_ev, _window, cx| {
                                if let Some(v) = w.upgrade() {
                                    v.update(cx, |this, cx| {
                                        this.file_action_menu_target = None;
                                        cx.notify();
                                    });
                                }
                            }
                        },
                    ))),
            )
            .into_any_element()
    }

    fn render_send_device_picker_modal(
        &self,
        weak: &WeakEntity<SafeWritingView>,
        pal: &theme::Palette,
        _cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let Some(bare_name) = self.send_device_picker_target.clone() else {
            return div().into_any_element();
        };
        let mut list = div()
            .id("send-picker-list")
            .max_h(px(320.))
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.send_picker_scroll)
            .flex()
            .flex_col()
            .gap(px(6.));

        if self.sync_peers.is_empty() {
            list = list.child(
                div()
                    .py_4()
                    .text_size(px(13.))
                    .text_color(pal.text_muted)
                    .child("正在搜索附近设备…"),
            );
        }
        for peer in &self.sync_peers {
            let pid = peer.id.clone();
            let sel = format!("send-device-item-{}", peer.id);
            let pname = peer.name.clone();
            let pip = format!("{}:{}", peer.ip, peer.port);
            let bare_for_send = bare_name.clone();
            let w_row = weak.clone();
            list = list.child(
                div()
                    .id(format!("send-device-item-{}", peer.id))
                    .debug_selector(move || sel.clone())
                    .w_full()
                    .px_3()
                    .py_2()
                    .rounded(px(8.))
                    .bg(pal.bg_card)
                    .border_1()
                    .border_color(pal.border_faint)
                    .cursor_pointer()
                    .hover(|s| s.bg(pal.hover_bg))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(14.))
                            .text_color(pal.text_primary)
                            .child(pname),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(pal.text_muted)
                            .child(pip),
                    )
                    .on_click(move |_ev, _window, cx| {
                        if let Some(v) = w_row.upgrade() {
                            let peer_key = pid.clone();
                            let bare = bare_for_send.clone();
                            v.update(cx, |this, cx| {
                                this.send_device_picker_target = None;
                                this.send_local_file_to_peer(&bare, &peer_key, cx);
                            });
                        }
                    }),
            );
        }

        div()
            .id("send-picker-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(gpui::rgba(0x00000077))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(560.))
                    .rounded(px(12.))
                    .bg(pal.bg_modal)
                    .border_1()
                    .border_color(pal.border_faint)
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_base()
                                    .child(format!("发送《{bare_name}》到设备")),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(Self::sync_overlay_btn(
                                        "send-picker-refresh-btn",
                                        "重新搜索",
                                        pal.hover_bg,
                                        pal.text_primary,
                                        pal,
                                        {
                                            let w = weak.clone();
                                            move |_ev, _window, cx| {
                                                if let Some(v) = w.upgrade() {
                                                    v.update(cx, |this, _cx| {
                                                        if let Some(engine) =
                                                            this.sync_engine.as_ref()
                                                        {
                                                            engine.send_beacon_now();
                                                        }
                                                    });
                                                }
                                            }
                                        },
                                    ))
                                    .child(Self::sync_overlay_btn(
                                        "send-picker-close-btn",
                                        "取消",
                                        pal.hover_bg,
                                        pal.text_primary,
                                        pal,
                                        {
                                            let w = weak.clone();
                                            move |_ev, _window, cx| {
                                                if let Some(v) = w.upgrade() {
                                                    v.update(cx, |this, cx| {
                                                        this.send_device_picker_target = None;
                                                        cx.notify();
                                                    });
                                                }
                                            }
                                        },
                                    )),
                            ),
                    )
                    .child(list),
            )
            .into_any_element()
    }

    fn render_sync_overlay(
        &mut self,
        weak: &WeakEntity<SafeWritingView>,
        pal: &theme::Palette,
        _cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let status = self.sync_status.clone();
        let peers = self.sync_peers.clone();
        let cfg_port = self.sync_cfg.port;

        let mut peer_list = div()
            .id("sync-peer-list")
            .max_h(px(260.))
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.sync_peers_scroll)
            .flex()
            .flex_col()
            .gap(px(6.));

        if peers.is_empty() {
            peer_list = peer_list.child(
                div()
                    .py_3()
                    .text_size(px(13.))
                    .text_color(pal.text_muted)
                    .child("正在局域网内自动搜索设备…"),
            );
        }
        for peer in &peers {
            peer_list = peer_list.child(
                div()
                    .w_full()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .bg(pal.bg_card)
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(pal.text_primary)
                            .child(peer.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(pal.text_muted)
                            .child(format!("{}:{}", peer.ip, peer.port)),
                    ),
            );
        }

        div()
            .id("sync-overlay-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(gpui::rgba(0x00000077))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(640.))
                    .rounded(px(12.))
                    .bg(pal.bg_modal)
                    .border_1()
                    .border_color(pal.border_faint)
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(div().text_base().child("局域网文件同步"))
                            .child(Self::sync_overlay_btn(
                                "sync-close-btn",
                                "关闭",
                                pal.hover_bg,
                                pal.text_primary,
                                pal,
                                {
                                    let w = weak.clone();
                                    move |_ev, _window, cx| {
                                        if let Some(v) = w.upgrade() {
                                            v.update(cx, |this, cx| {
                                                this.sync_overlay_open = false;
                                                cx.notify();
                                            });
                                        }
                                    }
                                },
                            )),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(pal.text_muted)
                                    .child("端口"),
                            )
                            .child(div().w(px(105.)).child(Input::new(&self.sync_port_input)))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(pal.text_muted)
                                    .child("本机名称"),
                            )
                            .child(div().w(px(180.)).child(Input::new(&self.sync_name_input)))
                            .child(Self::sync_overlay_btn(
                                "sync-random-name-btn",
                                "随机昵称",
                                pal.hover_bg,
                                pal.text_primary,
                                pal,
                                {
                                    let w = weak.clone();
                                    move |_ev, window, cx| {
                                        if let Some(v) = w.upgrade() {
                                            v.update(cx, |this, cx| {
                                                this.randomize_sync_name(window, cx);
                                            });
                                        }
                                    }
                                },
                            ))
                            .child(Self::sync_overlay_btn(
                                "sync-save-settings-btn",
                                "保存设置",
                                pal.accent,
                                pal.accent_text,
                                pal,
                                {
                                    let w = weak.clone();
                                    move |_ev, _window, cx| {
                                        if let Some(v) = w.upgrade() {
                                            v.update(cx, |this, cx| {
                                                if let Err(e) = this.apply_sync_settings_inputs(cx)
                                                {
                                                    this.sync_status = e.clone().into();
                                                    this.status = e.into();
                                                    this.status_is_error = true;
                                                    cx.notify();
                                                }
                                            });
                                        }
                                    }
                                },
                            )),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(pal.text_primary)
                                    .child("收到文件时需确认"),
                            )
                            .child(Self::sync_overlay_btn(
                                "sync-confirm-receive-btn",
                                if self.sync_cfg.confirm_receive {
                                    "已开启"
                                } else {
                                    "已关闭"
                                },
                                if self.sync_cfg.confirm_receive {
                                    pal.accent
                                } else {
                                    pal.hover_bg
                                },
                                if self.sync_cfg.confirm_receive {
                                    pal.accent_text
                                } else {
                                    pal.text_primary
                                },
                                pal,
                                {
                                    let w = weak.clone();
                                    move |_ev, _window, cx| {
                                        if let Some(v) = w.upgrade() {
                                            v.update(cx, |this, cx| {
                                                let next = !this.sync_cfg.confirm_receive;
                                                this.sync_cfg.confirm_receive = next;
                                                if let Some(engine) = this.sync_engine.as_ref() {
                                                    engine.set_confirm_receive(next);
                                                }
                                                let _ = save_sync_settings_file(
                                                    &this.sync_settings_file_path,
                                                    &this.sync_cfg,
                                                );
                                                cx.notify();
                                            });
                                        }
                                    }
                                },
                            )),
                    )
                    .child(
                        div()
                            .w_full()
                            .px_2()
                            .py_1p5()
                            .rounded(px(6.))
                            .id("sync-status-banner")
                            .debug_selector(|| "sync-status-banner".to_string())
                            .bg(pal.bg_card)
                            .text_size(px(12.))
                            .text_color(pal.text_primary)
                            .child(status),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .child(format!("附近设备（{}）", self.sync_peers.len())),
                    )
                    .child(peer_list)
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(pal.text_muted)
                            .child(format!(
                                "默认端口 {}",
                                if cfg_port > 0 {
                                    cfg_port
                                } else {
                                    DEFAULT_SYNC_PORT
                                }
                            )),
                    ),
            )
            .into_any_element()
    }

    fn render_receive_request_modal(
        &self,
        weak: &WeakEntity<SafeWritingView>,
        pal: &theme::Palette,
    ) -> gpui::AnyElement {
        let Some(req) = self.receive_requests.front() else {
            return div().into_any_element();
        };
        let size_kb = format!("{:.1} KB", req.size as f64 / 1024.0);
        div()
            .id("receive-request-backdrop")
            .debug_selector(|| "receive-request-backdrop".to_string())
            .absolute()
            .inset_0()
            .occlude()
            .bg(gpui::rgba(0x00000099))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(480.))
                    .rounded(px(12.))
                    .bg(pal.bg_modal)
                    .border_1()
                    .border_color(pal.border_faint)
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_base()
                            .text_color(pal.text_primary)
                            .child("收到文件传输请求"),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(pal.text_primary)
                            .child(format!(
                                "设备「{}」请求发送文件《{}》（{}），是否接收？",
                                req.peer_name, req.bare_name, size_kb
                            )),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .justify_end()
                            .gap_2()
                            .child(Self::sync_overlay_btn(
                                "receive-reject-btn",
                                "拒绝",
                                pal.hover_bg,
                                pal.text_primary,
                                pal,
                                {
                                    let w = weak.clone();
                                    move |_ev, _window, cx| {
                                        if let Some(v) = w.upgrade() {
                                            v.update(cx, |this, cx| {
                                                if let Some(r) = this.receive_requests.pop_front() {
                                                    let _ = r.reply_tx.send(false);
                                                }
                                                cx.notify();
                                            });
                                        }
                                    }
                                },
                            ))
                            .child(Self::sync_overlay_btn(
                                "receive-accept-btn",
                                "确认接收",
                                pal.accent,
                                pal.accent_text,
                                pal,
                                {
                                    let w = weak.clone();
                                    move |_ev, _window, cx| {
                                        if let Some(v) = w.upgrade() {
                                            v.update(cx, |this, cx| {
                                                if let Some(r) = this.receive_requests.pop_front() {
                                                    let _ = r.reply_tx.send(true);
                                                }
                                                cx.notify();
                                            });
                                        }
                                    }
                                },
                            )),
                    ),
            )
            .into_any_element()
    }

    fn render_sync_incoming_overlay(
        &mut self,
        weak: &WeakEntity<SafeWritingView>,
        pal: &theme::Palette,
        _cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let Some(item) = self.active_sync_incoming.clone() else {
            return div().into_any_element();
        };
        let is_clean = item.kind == IncomingKind::CleanUpdate;
        let name = item.incoming.bare_name.clone();
        let peer = item.incoming.peer_name.clone();

        let desc = if is_clean {
            if item.identical {
                "哈希比对一致：上次接收后本机文件未改动，发送端文件与当前内容一致。".to_string()
            } else {
                format!(
                    "哈希比对通过：本机文件与上次接收时一致（未改动），这是来自「{peer}」的更新。点击「直接覆盖」即可。"
                )
            }
        } else {
            format!(
                "本机已存在同名文件《{name}》，且与上次同步哈希记录不一致（本地可能有独立修改）。可改名保存保留两份，或确认警告后覆盖。"
            )
        };

        div()
            .id("sync-incoming-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(gpui::rgba(0x00000088))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(560.))
                    .rounded(px(12.))
                    .bg(pal.bg_modal)
                    .border_1()
                    .border_color(if is_clean { pal.accent } else { pal.danger })
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().text_base().child(if is_clean {
                        format!("这是对《{name}》的更新")
                    } else {
                        format!("收到同名文件《{name}》")
                    }))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(pal.text_muted)
                            .child(format!("来自设备：{peer}")),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(if is_clean { pal.success } else { pal.danger })
                            .child(desc),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(pal.text_muted)
                                    .child("新文件名:"),
                            )
                            .child(div().w(px(280.)).child(Input::new(&self.sync_rename_input))),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .justify_end()
                            .gap_2()
                            .child(Self::sync_overlay_btn(
                                "sync-ignore-incoming-btn",
                                "忽略",
                                pal.hover_bg,
                                pal.text_primary,
                                pal,
                                {
                                    let w = weak.clone();
                                    move |_ev, _window, cx| {
                                        if let Some(v) = w.upgrade() {
                                            v.update(cx, |this, cx| {
                                                this.ignore_current_sync_incoming(cx)
                                            });
                                        }
                                    }
                                },
                            ))
                            .child(Self::sync_overlay_btn(
                                "sync-rename-incoming-btn",
                                "改名保存",
                                pal.hover_bg,
                                pal.text_primary,
                                pal,
                                {
                                    let w = weak.clone();
                                    move |_ev, _window, cx| {
                                        if let Some(v) = w.upgrade() {
                                            v.update(cx, |this, cx| {
                                                let _ = this.apply_sync_rename_current(cx);
                                            });
                                        }
                                    }
                                },
                            ))
                            .child(if is_clean {
                                Self::sync_overlay_btn(
                                    "sync-direct-overwrite-btn",
                                    "直接覆盖",
                                    pal.accent,
                                    pal.accent_text,
                                    pal,
                                    {
                                        let w = weak.clone();
                                        move |_ev, _window, cx| {
                                            if let Some(v) = w.upgrade() {
                                                v.update(cx, |this, cx| {
                                                    this.apply_sync_overwrite_current(cx)
                                                });
                                            }
                                        }
                                    },
                                )
                            } else {
                                Self::sync_overlay_btn(
                                    "sync-conflict-overwrite-btn",
                                    "覆盖已有文件（警告）",
                                    pal.danger,
                                    gpui::white(),
                                    pal,
                                    {
                                        let w = weak.clone();
                                        move |_ev, _window, cx| {
                                            if let Some(v) = w.upgrade() {
                                                v.update(cx, |this, cx| {
                                                    this.confirm_overwrite_warning = true;
                                                    cx.notify();
                                                });
                                            }
                                        }
                                    },
                                )
                            }),
                    ),
            )
            .into_any_element()
    }

    fn render_sync_overwrite_warning(
        &self,
        weak: &WeakEntity<SafeWritingView>,
        pal: &theme::Palette,
        _cx: &Context<Self>,
    ) -> gpui::AnyElement {
        let name = self
            .active_sync_incoming
            .as_ref()
            .map(|i| i.incoming.bare_name.clone())
            .unwrap_or_default();
        div()
            .id("sync-overwrite-warning-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(gpui::rgba(0x00000099))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(470.))
                    .rounded(px(12.))
                    .bg(pal.bg_modal)
                    .border_1()
                    .border_color(pal.danger)
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(div().text_base().text_color(pal.danger).child("警告：覆盖已有文件"))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(pal.text_primary)
                            .child(format!("确定要覆盖《{name}》吗？覆盖后本地同名文件当前内容将被永久替换，不可恢复！")),
                    )
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(Self::sync_overlay_btn(
                                "sync-cancel-overwrite-warn",
                                "取消",
                                pal.hover_bg,
                                pal.text_primary,
                                pal,
                                {
                                    let w = weak.clone();
                                    move |_ev, _window, cx| {
                                        if let Some(v) = w.upgrade() {
                                            v.update(cx, |this, cx| {
                                                this.confirm_overwrite_warning = false;
                                                cx.notify();
                                            });
                                        }
                                    }
                                },
                            ))
                            .child(Self::sync_overlay_btn(
                                "sync-confirm-overwrite-warn",
                                "确认覆盖（不可恢复）",
                                pal.danger,
                                gpui::white(),
                                pal,
                                {
                                    let w = weak.clone();
                                    move |_ev, _window, cx| {
                                        if let Some(v) = w.upgrade() {
                                            v.update(cx, |this, cx| this.apply_sync_overwrite_current(cx));
                                        }
                                    }
                                },
                            )),
                    ),
            )
            .into_any_element()
    }
}
