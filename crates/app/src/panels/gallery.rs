use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
};

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FontWeight, ImageSource,
    InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledImage as _, Subscription,
    Window, div, img, px,
};
use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputState},
};
use safe_writing_core::AppCore;

use crate::images::{
    ImageCache, cache_png_image, fallback_image, rebuild_image_cache, to_png_bytes,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GalleryEvent {
    InsertDigest(String),
    ImagesChanged,
    Close,
}

pub struct GalleryPanel {
    core: Entity<AppCore>,
    cache: ImageCache,
    path_input: Entity<InputState>,
    scroll: ScrollHandle,
    confirm_delete: Option<String>,
    status: Option<String>,
    status_is_error: bool,
    _subscriptions: Vec<Subscription>,
}

impl GalleryPanel {
    pub fn new(
        core: Entity<AppCore>,
        cache: ImageCache,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        rebuild_image_cache(core.read(cx), &cache);
        let path_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("/path/to/image.png 或 file:///.../image.png")
        });
        let observe = cx.observe(&core, |_, _, cx| {
            cx.notify();
        });
        Self {
            core,
            cache,
            path_input,
            scroll: ScrollHandle::new(),
            confirm_delete: None,
            status: None,
            status_is_error: false,
            _subscriptions: vec![observe],
        }
    }

    pub fn is_referenced(digest: &str, referenced: &HashSet<String>) -> bool {
        referenced.contains(&digest.to_ascii_lowercase())
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        rebuild_image_cache(self.core.read(cx), &self.cache);
        self.status = Some("图库已刷新".to_string());
        self.status_is_error = false;
        cx.notify();
    }

    pub fn insert_digest(&self, digest: &str, cx: &mut Context<Self>) {
        cx.emit(GalleryEvent::InsertDigest(digest.to_string()));
    }

    pub fn request_delete(&mut self, digest: impl Into<String>, cx: &mut Context<Self>) {
        self.confirm_delete = Some(digest.into());
        cx.notify();
    }

    pub fn cancel_delete(&mut self, cx: &mut Context<Self>) {
        self.confirm_delete = None;
        cx.notify();
    }

    pub fn confirm_delete_now(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(digest) = self.confirm_delete.take() else {
            return false;
        };
        let result = self.core.update(cx, |core, cx| {
            let result = core.delete_image(&digest);
            cx.notify();
            result
        });
        rebuild_image_cache(self.core.read(cx), &self.cache);
        cx.notify();
        match result {
            Ok(()) => {
                self.status = Some("已删除图片".to_string());
                self.status_is_error = false;
                cx.emit(GalleryEvent::ImagesChanged);
                true
            }
            Err(err) => {
                self.status = Some(format!("删除图片失败: {err}"));
                self.status_is_error = true;
                false
            }
        }
    }

    pub fn unreferenced_digests(&self, cx: &App) -> Vec<String> {
        let core = self.core.read(cx);
        let referenced: HashSet<String> = core
            .find_referenced_digests()
            .unwrap_or_default()
            .into_iter()
            .map(|d| d.to_ascii_lowercase())
            .collect();
        core.get_images()
            .unwrap_or_default()
            .into_iter()
            .map(|info| info.digest)
            .filter(|digest| !Self::is_referenced(digest, &referenced))
            .collect()
    }

    pub fn cleanup_unreferenced(&mut self, cx: &mut Context<Self>) -> usize {
        let targets = self.unreferenced_digests(cx);
        if targets.is_empty() {
            return 0;
        }
        let deleted = self.core.update(cx, |core, cx| {
            let mut deleted = 0;
            for digest in &targets {
                if core.delete_image(digest).is_ok() {
                    deleted += 1;
                }
            }
            cx.notify();
            deleted
        });
        rebuild_image_cache(self.core.read(cx), &self.cache);
        self.confirm_delete = None;
        self.status = Some(format!("已清理 {deleted} 张未引用图片"));
        self.status_is_error = false;
        if deleted > 0 {
            cx.emit(GalleryEvent::ImagesChanged);
        }
        cx.notify();
        deleted
    }

    pub fn import_from_path(
        &mut self,
        raw_path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let path = normalize_image_path(raw_path);
        if path.as_os_str().is_empty() {
            return self.import_failed("请输入图片文件路径".to_string(), cx);
        }
        let bytes =
            std::fs::read(&path).map_err(|e| format!("读取文件失败 ({}): {e}", path.display()));
        let bytes = match bytes {
            Ok(bytes) => bytes,
            Err(msg) => return self.import_failed(msg, cx),
        };
        let Some(png) = to_png_bytes(&bytes) else {
            return self.import_failed(
                "所选文件不是可识别的图片格式（支持 PNG/JPEG/WebP/GIF 等）".to_string(),
                cx,
            );
        };
        let result = self.core.update(cx, |core, cx| {
            let result = core.insert_image(&png).map_err(|e| e.to_string());
            cx.notify();
            result
        });
        match result {
            Ok(digest) => {
                rebuild_image_cache(self.core.read(cx), &self.cache);
                self.path_input.update(cx, |input, cx| {
                    input.set_value("", window, cx);
                });
                let short: String = digest.chars().take(8).collect();
                self.status = Some(format!(
                    "已导入并去重，摘要: {short}（点击卡片「插入正文」即可插入）"
                ));
                self.status_is_error = false;
                cx.emit(GalleryEvent::ImagesChanged);
                cx.notify();
                Ok(digest)
            }
            Err(err) => self.import_failed(format!("导入图片失败: {err}"), cx),
        }
    }

    fn import_failed(&mut self, message: String, cx: &mut Context<Self>) -> Result<String, String> {
        self.status = Some(message.clone());
        self.status_is_error = true;
        cx.notify();
        Err(message)
    }

    fn thumbnail_for(
        &self,
        digest: &str,
        fallback: &Arc<gpui::Image>,
        cx: &App,
    ) -> Arc<gpui::Image> {
        if let Ok(map) = self.cache.read()
            && let Some(img) = map.get(digest)
        {
            return img.clone();
        }
        if let Some(raw) = self
            .core
            .read(cx)
            .image_bytes_by_digest(digest)
            .map(|bytes| bytes.to_vec())
            && let Some(png) = to_png_bytes(&raw)
        {
            cache_png_image(&self.cache, digest, &png);
        }
        self.cache
            .read()
            .ok()
            .and_then(|map| map.get(digest).cloned())
            .unwrap_or_else(|| fallback.clone())
    }
}

impl EventEmitter<GalleryEvent> for GalleryPanel {}

impl Render for GalleryPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = crate::theme::colors(cx);
        let (no_session, images, referenced) = {
            let core = self.core.read(cx);
            let no_session = core.current_session.is_none();
            let images = core.get_images().unwrap_or_default();
            let referenced: HashSet<String> = core
                .find_referenced_digests()
                .unwrap_or_default()
                .into_iter()
                .map(|d| d.to_ascii_lowercase())
                .collect();
            (no_session, images, referenced)
        };

        let referenced_count = images
            .iter()
            .filter(|info| Self::is_referenced(&info.digest, &referenced))
            .count();
        let unreferenced_count = images.len() - referenced_count;
        let summary = if no_session {
            "图库".to_string()
        } else {
            format!("共 {} 张 · 已引用 {} 张", images.len(), referenced_count)
        };

        let fallback = fallback_image();
        let thumbnails: HashMap<String, Arc<gpui::Image>> = if no_session {
            HashMap::new()
        } else {
            images
                .iter()
                .map(|info| {
                    (
                        info.digest.clone(),
                        self.thumbnail_for(&info.digest, &fallback, cx),
                    )
                })
                .collect()
        };

        let mut root = div()
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .bg(colors.background)
            .text_color(colors.foreground)
            .font_family(SharedString::from(crate::theme::FONT_FAMILY))
            .text_size(px(12.));

        let top_bar = div()
            .w_full()
            .px_3()
            .py_2()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .border_b_1()
            .border_color(colors.border)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(13.))
                    .child(summary),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("gallery-refresh")
                            .label("刷新")
                            .small()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    )
                    .child(
                        Button::new("gallery-cleanup-unreferenced")
                            .label(format!("清理未引用 ({unreferenced_count})"))
                            .small()
                            .secondary()
                            .disabled(unreferenced_count == 0)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let _ = this.cleanup_unreferenced(cx);
                            })),
                    )
                    .child(
                        Button::new("gallery-close")
                            .label("关闭")
                            .small()
                            .ghost()
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(GalleryEvent::Close);
                            })),
                    ),
            );

        let import_row = div()
            .w_full()
            .px_3()
            .py_2()
            .flex()
            .items_center()
            .gap_2()
            .border_b_1()
            .border_color(colors.border)
            .child(div().flex_1().child(Input::new(&self.path_input).w_full()))
            .child(
                Button::new("gallery-import")
                    .label("导入图片")
                    .small()
                    .primary()
                    .on_click(cx.listener(|this, _, window, cx| {
                        let path = this.path_input.read(cx).value().to_string();
                        let _ = this.import_from_path(&path, window, cx);
                    })),
            );

        root = root.child(top_bar).child(import_row);

        if let Some(status) = &self.status {
            let color = if self.status_is_error {
                colors.danger
            } else {
                colors.success
            };
            root = root.child(
                div()
                    .px_3()
                    .py_1()
                    .text_size(px(11.5))
                    .text_color(color)
                    .child(status.clone()),
            );
        }

        let scroll_body = div()
            .id("gallery-scroll")
            .w_full()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p_3();

        if no_session {
            root.child(
                scroll_body.child(
                    div()
                        .w_full()
                        .py_8()
                        .flex()
                        .justify_center()
                        .text_color(colors.muted_foreground)
                        .child("请先解锁笔记本后再查看图库"),
                ),
            )
        } else if images.is_empty() {
            root.child(
                scroll_body.child(
                    div()
                        .w_full()
                        .py_8()
                        .flex()
                        .justify_center()
                        .text_color(colors.muted_foreground)
                        .child("暂无图片，可在上方输入本地图片路径导入"),
                ),
            )
        } else {
            let mut grid = div().flex().flex_wrap().gap_3();
            for info in &images {
                let digest = info.digest.clone();
                let short_digest: String = digest.chars().take(8).collect();
                let is_referenced = Self::is_referenced(&digest, &referenced);
                let is_confirming = self.confirm_delete.as_deref() == Some(digest.as_str());
                let thumb = thumbnails
                    .get(&digest)
                    .cloned()
                    .unwrap_or_else(|| fallback.clone());

                let insert_digest = digest.clone();
                let delete_digest = digest.clone();
                let cancel_digest = digest.clone();

                let mut card = div()
                    .w(px(176.))
                    .p_2()
                    .rounded_md()
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.popover)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .w_full()
                            .h(px(104.))
                            .rounded_sm()
                            .bg(colors.background)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                img(ImageSource::Image(thumb))
                                    .w(px(160.))
                                    .h(px(98.))
                                    .object_fit(ObjectFit::Contain),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .child(format!("#{}  {}", info.index, short_digest)),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(if is_referenced {
                                colors.success
                            } else {
                                colors.warning
                            })
                            .child(if is_referenced {
                                "正文引用中"
                            } else {
                                "未被引用"
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(
                                Button::new(format!("gallery-insert-{digest}"))
                                    .label("插入正文")
                                    .xsmall()
                                    .primary()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.insert_digest(&insert_digest, cx);
                                    })),
                            )
                            .child(
                                Button::new(format!("gallery-delete-{digest}"))
                                    .label("删除")
                                    .xsmall()
                                    .ghost()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.request_delete(delete_digest.clone(), cx);
                                    })),
                            ),
                    );

                if is_confirming {
                    let mut warning = div()
                        .text_size(px(11.))
                        .text_color(colors.danger)
                        .child("确认删除这张图片？");
                    if is_referenced {
                        warning =
                            warning.child("⚠ 此图片仍被正文引用，删除后正文中的图片将无法显示。");
                    }
                    card = card.child(warning).child(
                        div()
                            .flex()
                            .gap_1()
                            .child(
                                Button::new(format!("gallery-confirm-delete-{digest}"))
                                    .label("确认删除")
                                    .xsmall()
                                    .danger()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let _ = this.confirm_delete_now(cx);
                                    })),
                            )
                            .child(
                                Button::new(format!("gallery-cancel-delete-{cancel_digest}"))
                                    .label("取消")
                                    .xsmall()
                                    .ghost()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.cancel_delete(cx);
                                    })),
                            ),
                    );
                }
                grid = grid.child(card);
            }
            root.child(scroll_body.child(grid))
        }
    }
}

pub fn normalize_image_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    let without_scheme = trimmed
        .strip_prefix("file://")
        .or_else(|| trimmed.strip_prefix("FILE://"))
        .unwrap_or(trimmed);
    let raw_bytes = without_scheme.as_bytes();
    let mut decoded = Vec::with_capacity(raw_bytes.len());
    let mut i = 0;
    while i < raw_bytes.len() {
        if raw_bytes[i] == b'%'
            && i + 2 < raw_bytes.len()
            && let (Some(hi), Some(lo)) = (hex_digit(raw_bytes[i + 1]), hex_digit(raw_bytes[i + 2]))
        {
            decoded.push(hi * 16 + lo);
            i += 3;
            continue;
        }
        decoded.push(raw_bytes[i]);
        i += 1;
    }
    PathBuf::from(String::from_utf8_lossy(&decoded).into_owned())
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, collections::HashSet, rc::Rc};

    use gpui::{TestAppContext, VisualTestContext};
    use safe_writing_core::config::Config;

    use super::*;
    use crate::images::{distinct_sample_png, sample_illustration_png};

    fn draw_panel(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| {
            let _ = window.draw(cx);
            window.simulate_next_frame(cx);
        });
    }

    fn make_core(dir: &std::path::Path) -> AppCore {
        let data_dir = dir.join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let config = Config {
            data_dir: data_dir.to_string_lossy().into_owned(),
            theme: "dark".to_string(),
            ..Default::default()
        };
        let mut core = AppCore::with_config_path(config, dir.join("config.toml"));
        core.create_file("nb", "pw").unwrap();
        core.open_and_decrypt("nb", "pw").unwrap();
        core.add_passage("第一章").unwrap();
        core
    }

    fn third_sample_png() -> Vec<u8> {
        let buf = image::RgbImage::from_pixel(32, 24, image::Rgb([220, 40, 60]));
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(buf)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn normalizes_file_uri_and_percent_encoding() {
        assert_eq!(
            normalize_image_path("  file:///tmp/a%20b.png  "),
            PathBuf::from("/tmp/a b.png")
        );
        assert_eq!(
            normalize_image_path("/tmp/plain.png"),
            PathBuf::from("/tmp/plain.png")
        );
    }

    #[gpui::test]
    fn gallery_reference_import_and_delete_flow(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::apply_theme("dark", cx);
        });
        let tmp = tempfile::tempdir().unwrap();
        let mut core = make_core(tmp.path());
        let png1 = sample_illustration_png();
        let png2 = distinct_sample_png();
        let d1 = core.insert_image(&png1).unwrap();
        let d2 = core.insert_image(&png2).unwrap();
        core.update_passage_content(0, format!("![x]({d1})"))
            .unwrap();

        let cache: ImageCache = Arc::new(std::sync::RwLock::new(HashMap::new()));
        rebuild_image_cache(&core, &cache);
        let core_entity = cx.new(|_| core);
        let cache_for_view = cache.clone();
        let (panel, vcx) = cx.add_window_view(move |window, cx| {
            GalleryPanel::new(core_entity, cache_for_view, window, cx)
        });
        draw_panel(vcx);

        let referenced = vcx.update(|_, cx| {
            let core_ref = panel.read(cx).core.read(cx);
            let refs: HashSet<String> = core_ref
                .find_referenced_digests()
                .unwrap()
                .into_iter()
                .map(|d| d.to_ascii_lowercase())
                .collect();
            assert!(GalleryPanel::is_referenced(&d1, &refs));
            assert!(!GalleryPanel::is_referenced(&d2, &refs));
            assert_eq!(
                GalleryPanel::unreferenced_digests(panel.read(cx), cx).len(),
                1
            );
            refs
        });
        assert_eq!(referenced.len(), 1);

        let events = Rc::new(RefCell::new(Vec::new()));
        let events_for_sub = events.clone();
        vcx.update(|_, cx| {
            cx.subscribe(&panel, move |_panel, ev: &GalleryEvent, _cx| {
                events_for_sub.borrow_mut().push(ev.clone());
            })
            .detach();
        });

        let import_path = tmp.path().join("my pic.png");
        std::fs::write(&import_path, third_sample_png()).unwrap();
        let uri = format!(
            "file://{}",
            import_path.to_string_lossy().replace(' ', "%20")
        );
        let imported_digest =
            vcx.update(|window, cx| panel.update(cx, |p, cx| p.import_from_path(&uri, window, cx)));
        let d3 = imported_digest.expect("import from file URI should succeed");
        assert_ne!(d3, d1);
        assert_ne!(d3, d2);
        assert!(events.borrow().contains(&GalleryEvent::ImagesChanged));
        assert!(cache.read().unwrap().contains_key(&d3));

        let bad_file = tmp.path().join("not_image.txt");
        std::fs::write(&bad_file, b"not an image").unwrap();
        let bad_result = vcx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.import_from_path(bad_file.to_str().unwrap(), window, cx)
            })
        });
        assert!(bad_result.is_err());
        draw_panel(vcx);
        assert_eq!(core_entity_count(&panel, vcx), 3);

        vcx.update(|_, cx| {
            panel.update(cx, |p, cx| p.request_delete(&d2, cx));
            let target = panel.read(cx).confirm_delete.clone();
            assert_eq!(target.as_deref(), Some(d2.as_str()));
            assert!(panel.update(cx, |p, cx| p.confirm_delete_now(cx)));
        });
        assert!(events.borrow().contains(&GalleryEvent::ImagesChanged));
        assert!(!cache.read().unwrap().contains_key(&d2));
        assert_eq!(cache.read().unwrap().len(), 2);

        vcx.update(|_, cx| {
            panel.update(cx, |p, cx| p.insert_digest(&d1, cx));
        });
        assert!(
            events
                .borrow()
                .contains(&GalleryEvent::InsertDigest(d1.clone()))
        );

        vcx.update(|_, cx| {
            let removed = panel.update(cx, |p, cx| p.cleanup_unreferenced(cx));
            assert_eq!(removed, 1);
        });
        assert_eq!(core_entity_count(&panel, vcx), 1);
        assert!(cache.read().unwrap().contains_key(&d1));

        draw_panel(vcx);
    }

    fn core_entity_count(panel: &Entity<GalleryPanel>, cx: &mut VisualTestContext) -> usize {
        cx.update(|_, cx| panel.read(cx).core.read(cx).get_images().unwrap().len())
    }
}
