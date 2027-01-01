pub mod dialogs;
pub mod images;
pub mod panels;
pub mod theme;

#[cfg(test)]
mod app_tests;

use std::{
    borrow::Cow,
    collections::HashMap,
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
    window_border,
};
use gpui_kit::prelude::FluentBuilder as _;
use markdown_editor::{BlockEditor, BlockEditorEvent, BlockEditorState, ClipboardPolicy};
use safe_writing_core::{
    AppCore, ChatMessage, FileMode,
    config::{self, Config},
    core::ConfigUpdate,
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
        self.gallery_view = None;
        self.gallery_sub = None;
        self.editing_chat_message_id = None;
        self.confirm_delete_chat_id = None;
        self.pending_chat_input_clear = true;
        self.status = SharedString::default();
        self.status_is_error = false;
        let _ = window;
        cx.notify();
    }

    /// Original Ctrl+L / Lock button: lock immediately if clean, or save first then lock.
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
        if from == to {
            return;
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
                .child(self.render_sidebar_card(&weak, &pal, &current_file, dirty, cx)),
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
            })
            .child(title_bar)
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

        window_border().child(root)
    }
}

impl SafeWritingView {
    fn render_sidebar_card(
        &mut self,
        weak: &WeakEntity<SafeWritingView>,
        pal: &theme::Palette,
        current_file: &str,
        _dirty: bool,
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
        let passages = self.core.read(cx).get_passages().unwrap_or_default();
        let num_images = self.core.read(cx).images().map(|i| i.len()).unwrap_or(0);
        let dirty = self.is_dirty(cx);
        let has_regular = !passages.is_empty();
        let num_passages = passages.len();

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
                        .w(px(22.))
                        .h(px(22.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .text_color(pal.text_muted)
                        .cursor_pointer()
                        .child("⋮")
                        .on_click(move |_ev, _window, cx| {
                            cx.stop_propagation();
                            if let Some(view) = w_menu.upgrade() {
                                view.update(cx, |this, cx| {
                                    this.passage_menu_open = if this.passage_menu_open == Some(idx)
                                    {
                                        None
                                    } else {
                                        Some(idx)
                                    };
                                    cx.notify();
                                });
                            }
                        }),
                );

            if menu_open {
                row = row.child(
                    div()
                        .absolute()
                        .right(px(4.))
                        .top(px(30.))
                        .w(px(110.))
                        .rounded(px(6.))
                        .bg(pal.bg_modal)
                        .border_1()
                        .border_color(pal.border_faint)
                        .p_1()
                        .child(
                            div()
                                .id(format!("passage-del-{idx}"))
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
                        ),
                );
            }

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
                .on_drop::<PassageDragData>(move |data: &PassageDragData, _window, cx| {
                    if let Some(view) = weak_drag_drop.upgrade() {
                        let from = data.from_index;
                        view.update(cx, |this, cx| {
                            this.move_passage_drag(from, idx, cx);
                        });
                    }
                });
            list = list.child(row);
        }

        if has_regular {
            let weak_bottom = weak.clone();
            list = list.child(
                div()
                    .id("passage-drop-bottom")
                    .h(px(12.))
                    .w_full()
                    .on_drop::<PassageDragData>(move |data: &PassageDragData, _window, cx| {
                        if let Some(view) = weak_bottom.upgrade() {
                            let from = data.from_index;
                            view.update(cx, |this, cx| {
                                this.move_passage_drag(from, num_passages, cx);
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
                    .child(if dirty {
                        Self::icon_button("passage-save", "save", "Save", false, &pal_c, {
                            let w = weak.clone();
                            move |_ev, _window, cx| {
                                if let Some(view) = w.upgrade() {
                                    view.update(cx, |this, cx| {
                                        let _ = this.save(cx);
                                    });
                                }
                            }
                        })
                    } else {
                        Self::icon_button("passage-lock", "lock", "Lock", false, &pal_c, {
                            let w = weak.clone();
                            move |_ev, window, cx| {
                                if let Some(view) = w.upgrade() {
                                    view.update(cx, |this, cx| this.lock_current_file(window, cx));
                                }
                            }
                        })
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
                                        .h(px(42.))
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
                .w_full()
                .rounded(px(8.))
                .px_4()
                .py_3()
                .bg(pal.bg_primary)
                .flex()
                .flex_col()
                .gap_2();

            let mut header = h_flex().w_full().items_center().justify_between().child(
                div()
                    .text_size(px(12.))
                    .text_color(pal.text_muted)
                    .child(ts_label),
            );

            if editing_id != Some(mid) {
                header = header.child(
                    h_flex()
                        .gap_1()
                        .child(
                            div()
                                .id(format!("chat-edit-btn-{mid}"))
                                .debug_selector(move || format!("chat-edit-btn-{mid}"))
                                .px_2()
                                .py_0p5()
                                .rounded(px(4.))
                                .text_size(px(12.))
                                .text_color(pal.text_muted)
                                .cursor_pointer()
                                .hover(move |s| s.bg(pal.hover_bg).text_color(pal.text_primary))
                                .child("Edit")
                                .on_click({
                                    let w = weak.clone();
                                    move |_ev, _window, cx| {
                                        if let Some(view) = w.upgrade() {
                                            view.update(cx, |this, cx| {
                                                this.start_edit_chat_message(mid, cx)
                                            });
                                        }
                                    }
                                }),
                        )
                        .child(
                            div()
                                .id(format!("chat-delete-btn-{mid}"))
                                .debug_selector(move || format!("chat-delete-btn-{mid}"))
                                .px_2()
                                .py_0p5()
                                .rounded(px(4.))
                                .text_size(px(12.))
                                .text_color(pal.danger)
                                .cursor_pointer()
                                .hover(move |s| s.bg(pal.hover_bg))
                                .child("Delete")
                                .on_click({
                                    let w = weak.clone();
                                    move |_ev, _window, cx| {
                                        if let Some(view) = w.upgrade() {
                                            view.update(cx, |this, cx| {
                                                this.request_delete_chat_message(mid, cx)
                                            });
                                        }
                                    }
                                }),
                        ),
                );
            }

            card = card.child(header);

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
                                "Save (Ctrl+S)",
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
                                "Lock (Ctrl+L)",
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
            gpui_kit::init(cx);
            if let Err(e) = register_app_fonts(cx) {
                eprintln!("font registration warning: {e}");
            }
            theme::apply_theme("dark", cx);
            markdown_editor::init(cx);
            cx.bind_keys([
                KeyBinding::new("ctrl-s", SaveDocument, Some("SafeWriting")),
                KeyBinding::new("ctrl-l", LockOrCloseFile, Some("SafeWriting")),
            ]);

            let mut options = TitleBar::window_options();
            options.window_bounds = Some(WindowBounds::Windowed(Bounds::new(
                point(px(60.), px(60.)),
                size(px(1440.), px(900.)),
            )));
            options.window_min_size = Some(size(px(960.), px(600.)));
            options.app_id = Some("safe-writing".to_string());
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
