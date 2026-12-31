use gpui::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div, px,
};
use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
};
use gpui_kit::prelude::FluentBuilder as _;
use safe_writing_core::AppCore;
use safe_writing_core::agent::session::{SessionMessage, ToolCallStatus};

const TAB_LABELS: [&str; 3] = ["角色", "关系", "键值"];

#[derive(Clone, Copy)]
enum CharTarget {
    Name,
    Desc,
    Aliases,
    Traits,
    Notes,
}

fn split_list(raw: &str) -> Vec<String> {
    raw.split([',', '，'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn join_list(items: &[String]) -> String {
    items.join(", ")
}

fn input_value(entity: &Entity<InputState>, cx: &App) -> String {
    entity.read(cx).value().to_string()
}

fn textarea_value(entity: &Entity<TextareaState>, cx: &App) -> String {
    entity.read(cx).value().to_string()
}

fn field_label(label: &'static str, muted: gpui::Hsla) -> gpui::Div {
    div()
        .text_size(px(11.))
        .text_color(muted)
        .child(label)
        .flex_shrink_0()
}

fn truncate_chars(s: &str, max: usize) -> String {
    let mut it = s.chars();
    let head: String = it.by_ref().take(max).collect();
    if it.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

pub struct WorkspacePanel {
    core: Entity<AppCore>,
    tab: usize,
    selected_char_id: Option<usize>,
    char_name: Entity<InputState>,
    char_desc: Entity<TextareaState>,
    char_aliases: Entity<InputState>,
    char_traits: Entity<InputState>,
    char_notes: Entity<TextareaState>,
    selected_rel_id: Option<usize>,
    rel_a: Entity<InputState>,
    rel_b: Entity<InputState>,
    rel_type: Entity<InputState>,
    rel_desc: Entity<TextareaState>,
    selected_kv_key: Option<String>,
    kv_search: Entity<InputState>,
    kv_key: Entity<InputState>,
    kv_cat: Entity<InputState>,
    kv_val: Entity<TextareaState>,
    kv_notes: Entity<TextareaState>,
    char_scroll: ScrollHandle,
    rel_scroll: ScrollHandle,
    kv_scroll: ScrollHandle,
    status: SharedString,
    status_is_error: bool,
    _subscriptions: Vec<Subscription>,
}

impl WorkspacePanel {
    pub fn new(core: Entity<AppCore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let char_name = cx.new(|cx| InputState::new(window, cx).placeholder("角色名称"));
        let char_desc = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("外貌、背景与定位")
                .rows(2)
        });
        let char_aliases = cx.new(|cx| InputState::new(window, cx).placeholder("别名，逗号分隔"));
        let char_traits =
            cx.new(|cx| InputState::new(window, cx).placeholder("性格特征，逗号分隔"));
        let char_notes = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("补充备注")
                .rows(2)
        });

        let rel_a = cx.new(|cx| InputState::new(window, cx).placeholder("角色A ID"));
        let rel_b = cx.new(|cx| InputState::new(window, cx).placeholder("角色B ID"));
        let rel_type =
            cx.new(|cx| InputState::new(window, cx).placeholder("如：师徒 / 敌对 / 同盟"));
        let rel_desc = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("关系描述")
                .rows(2)
        });

        let kv_search = cx.new(|cx| InputState::new(window, cx).placeholder("搜索键 / 分类 / 值"));
        let kv_key = cx.new(|cx| InputState::new(window, cx).placeholder("键 key"));
        let kv_cat = cx.new(|cx| InputState::new(window, cx).placeholder("如：地点 / 势力 / 物品"));
        let kv_val = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("值 value")
                .rows(2)
        });
        let kv_notes = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("备注 notes")
                .rows(2)
        });

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.observe(&core, |_this, _core, cx| cx.notify()));
        subscriptions.push(
            cx.subscribe(&kv_search, |this, _emitter, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.cx_refresh_kv(cx);
                }
            }),
        );

        Self {
            core,
            tab: 0,
            selected_char_id: None,
            char_name,
            char_desc,
            char_aliases,
            char_traits,
            char_notes,
            selected_rel_id: None,
            rel_a,
            rel_b,
            rel_type,
            rel_desc,
            selected_kv_key: None,
            kv_search,
            kv_key,
            kv_cat,
            kv_val,
            kv_notes,
            char_scroll: ScrollHandle::new(),
            rel_scroll: ScrollHandle::new(),
            kv_scroll: ScrollHandle::new(),
            status: SharedString::default(),
            status_is_error: false,
            _subscriptions: subscriptions,
        }
    }

    fn cx_refresh_kv(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }

    fn set_status(&mut self, msg: impl Into<SharedString>, is_error: bool, cx: &mut Context<Self>) {
        self.status = msg.into();
        self.status_is_error = is_error;
        cx.notify();
    }

    fn set_char_field(
        &self,
        target: CharTarget,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            CharTarget::Name => self
                .char_name
                .update(cx, |s, cx| s.set_value(value, window, cx)),
            CharTarget::Desc => self
                .char_desc
                .update(cx, |s, cx| s.set_value(value, window, cx)),
            CharTarget::Aliases => self
                .char_aliases
                .update(cx, |s, cx| s.set_value(value, window, cx)),
            CharTarget::Traits => self
                .char_traits
                .update(cx, |s, cx| s.set_value(value, window, cx)),
            CharTarget::Notes => self
                .char_notes
                .update(cx, |s, cx| s.set_value(value, window, cx)),
        }
    }

    fn select_character(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        let found = self
            .core
            .read(cx)
            .get_characters()
            .ok()
            .and_then(|list| list.into_iter().find(|c| c.id == id));
        if let Some(c) = found {
            self.selected_char_id = Some(c.id);
            self.set_char_field(CharTarget::Name, &c.name, window, cx);
            self.set_char_field(CharTarget::Desc, &c.description, window, cx);
            self.set_char_field(CharTarget::Aliases, &join_list(&c.aliases), window, cx);
            self.set_char_field(CharTarget::Traits, &join_list(&c.traits), window, cx);
            self.set_char_field(CharTarget::Notes, &c.notes, window, cx);
            self.status = SharedString::default();
        }
        cx.notify();
    }

    fn clear_char_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_char_id = None;
        for target in [
            CharTarget::Name,
            CharTarget::Desc,
            CharTarget::Aliases,
            CharTarget::Traits,
            CharTarget::Notes,
        ] {
            self.set_char_field(target, "", window, cx);
        }
    }

    fn save_new_character(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = input_value(&self.char_name, cx).trim().to_string();
        if name.is_empty() {
            self.set_status("角色名称不能为空", true, cx);
            return;
        }
        let desc = textarea_value(&self.char_desc, cx);
        let aliases = split_list(&input_value(&self.char_aliases, cx));
        let traits = split_list(&input_value(&self.char_traits, cx));
        let notes = textarea_value(&self.char_notes, cx);

        let result = self.core.update(cx, |core, cx| {
            let res = core.add_character(&name, &desc).and_then(|c| {
                core.update_character(
                    c.id,
                    Some(name.clone()),
                    Some(desc.clone()),
                    Some(aliases.clone()),
                    Some(traits.clone()),
                    Some(notes.clone()),
                )
            });
            cx.notify();
            res
        });
        match result {
            Ok(c) => {
                self.clear_char_form(window, cx);
                self.set_status(format!("已新增角色「{}」（#{}）", c.name, c.id), false, cx);
            }
            Err(e) => self.set_status(format!("新增角色失败：{e}"), true, cx),
        }
    }

    fn save_selected_character(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.selected_char_id else {
            self.set_status("请先选择一个角色", true, cx);
            return;
        };
        let name = input_value(&self.char_name, cx).trim().to_string();
        if name.is_empty() {
            self.set_status("角色名称不能为空", true, cx);
            return;
        }
        let desc = textarea_value(&self.char_desc, cx);
        let aliases = split_list(&input_value(&self.char_aliases, cx));
        let traits = split_list(&input_value(&self.char_traits, cx));
        let notes = textarea_value(&self.char_notes, cx);

        let result = self.core.update(cx, |core, cx| {
            let res = core.update_character(
                id,
                Some(name.clone()),
                Some(desc),
                Some(aliases),
                Some(traits),
                Some(notes),
            );
            cx.notify();
            res
        });
        match result {
            Ok(c) => self.set_status(format!("已保存角色「{}」", c.name), false, cx),
            Err(e) => self.set_status(format!("保存角色失败：{e}"), true, cx),
        }
    }

    fn delete_character(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        let result = self.core.update(cx, |core, cx| {
            let res = core.remove_character(id);
            cx.notify();
            res
        });
        match result {
            Ok(c) => {
                if self.selected_char_id == Some(id) {
                    self.clear_char_form(window, cx);
                }
                self.set_status(format!("已删除角色「{}」", c.name), false, cx);
            }
            Err(e) => self.set_status(format!("删除角色失败：{e}"), true, cx),
        }
    }

    fn select_relationship(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        let found = self
            .core
            .read(cx)
            .get_relationships()
            .ok()
            .and_then(|list| list.into_iter().find(|r| r.id == id));
        if let Some(r) = found {
            self.selected_rel_id = Some(r.id);
            self.rel_a.update(cx, |s, cx| {
                s.set_value(r.character_a_id.to_string(), window, cx)
            });
            self.rel_b.update(cx, |s, cx| {
                s.set_value(r.character_b_id.to_string(), window, cx)
            });
            self.rel_type.update(cx, |s, cx| {
                s.set_value(r.relationship_type.clone(), window, cx)
            });
            self.rel_desc
                .update(cx, |s, cx| s.set_value(r.description.clone(), window, cx));
            self.status = SharedString::default();
        }
        cx.notify();
    }

    fn add_relationship_now(&mut self, cx: &mut Context<Self>) {
        let raw_a = input_value(&self.rel_a, cx);
        let raw_b = input_value(&self.rel_b, cx);
        let a: usize = match raw_a.trim().parse() {
            Ok(v) => v,
            Err(_) => {
                self.set_status(
                    format!("角色A ID 无效：「{}」，请输入数字 ID", raw_a.trim()),
                    true,
                    cx,
                );
                return;
            }
        };
        let b: usize = match raw_b.trim().parse() {
            Ok(v) => v,
            Err(_) => {
                self.set_status(
                    format!("角色B ID 无效：「{}」，请输入数字 ID", raw_b.trim()),
                    true,
                    cx,
                );
                return;
            }
        };
        let rtype = input_value(&self.rel_type, cx).trim().to_string();
        if rtype.is_empty() {
            self.set_status("关系类型不能为空", true, cx);
            return;
        }
        let desc = textarea_value(&self.rel_desc, cx);
        let result = self.core.update(cx, |core, cx| {
            let res = core.add_relationship(a, b, &rtype, &desc);
            cx.notify();
            res
        });
        match result {
            Ok(r) => {
                self.selected_rel_id = Some(r.id);
                self.set_status("已新增关系", false, cx);
            }
            Err(e) => self.set_status(format!("新增关系失败：{e}"), true, cx),
        }
    }

    fn save_relationship_now(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected_rel_id else {
            self.set_status("请先选择要编辑的关系", true, cx);
            return;
        };
        let rtype = input_value(&self.rel_type, cx).trim().to_string();
        if rtype.is_empty() {
            self.set_status("关系类型不能为空", true, cx);
            return;
        }
        let desc = textarea_value(&self.rel_desc, cx);
        let result = self.core.update(cx, |core, cx| {
            let res = core.update_relationship(id, Some(rtype), Some(desc));
            cx.notify();
            res
        });
        match result {
            Ok(_) => self.set_status("已保存关系修改", false, cx),
            Err(e) => self.set_status(format!("保存关系失败：{e}"), true, cx),
        }
    }

    fn delete_relationship(&mut self, id: usize, cx: &mut Context<Self>) {
        let result = self.core.update(cx, |core, cx| {
            let res = core.remove_relationship(id);
            cx.notify();
            res
        });
        match result {
            Ok(_) => {
                if self.selected_rel_id == Some(id) {
                    self.selected_rel_id = None;
                }
                self.set_status("已删除关系", false, cx);
            }
            Err(e) => self.set_status(format!("删除关系失败：{e}"), true, cx),
        }
    }

    fn select_kv(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let found = self
            .core
            .read(cx)
            .get_kv_store()
            .ok()
            .and_then(|list| list.into_iter().find(|e| e.key == key));
        if let Some(e) = found {
            self.selected_kv_key = Some(e.key.clone());
            self.kv_key
                .update(cx, |s, cx| s.set_value(e.key.clone(), window, cx));
            self.kv_cat
                .update(cx, |s, cx| s.set_value(e.category.clone(), window, cx));
            self.kv_val
                .update(cx, |s, cx| s.set_value(e.value.clone(), window, cx));
            self.kv_notes
                .update(cx, |s, cx| s.set_value(e.notes.clone(), window, cx));
            self.status = SharedString::default();
        }
        cx.notify();
    }

    fn clear_kv_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_kv_key = None;
        self.kv_key.update(cx, |s, cx| s.set_value("", window, cx));
        self.kv_cat.update(cx, |s, cx| s.set_value("", window, cx));
        self.kv_val.update(cx, |s, cx| s.set_value("", window, cx));
        self.kv_notes
            .update(cx, |s, cx| s.set_value("", window, cx));
    }

    fn save_kv(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let key = input_value(&self.kv_key, cx).trim().to_string();
        if key.is_empty() {
            self.set_status("键 key 不能为空", true, cx);
            return;
        }
        let value = textarea_value(&self.kv_val, cx);
        let cat = input_value(&self.kv_cat, cx).trim().to_string();
        let notes = textarea_value(&self.kv_notes, cx);
        let old_key = self.selected_kv_key.clone();

        let result = self.core.update(cx, |core, cx| {
            let res = match &old_key {
                Some(old) if old != &key => core
                    .delete_kv(old)
                    .map(|_| ())
                    .and_then(|()| core.set_kv(&key, &value, &cat, &notes)),
                _ => core.set_kv(&key, &value, &cat, &notes),
            };
            cx.notify();
            res
        });
        match result {
            Ok(()) => {
                self.selected_kv_key = Some(key.clone());
                self.set_status(format!("已保存键值「{key}」"), false, cx);
            }
            Err(e) => self.set_status(format!("保存键值失败：{e}"), true, cx),
        }
    }

    fn delete_kv_entry(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let result = self.core.update(cx, |core, cx| {
            let res = core.delete_kv(key);
            cx.notify();
            res
        });
        match result {
            Ok(_) => {
                if self.selected_kv_key.as_deref() == Some(key) {
                    self.clear_kv_form(window, cx);
                }
                self.set_status(format!("已删除键值「{key}」"), false, cx);
            }
            Err(e) => self.set_status(format!("删除键值失败：{e}"), true, cx),
        }
    }

    fn render_status(&self, cx: &App) -> impl IntoElement {
        let colors = crate::theme::colors(cx);
        div()
            .flex_shrink_0()
            .w_full()
            .px_3()
            .py_1()
            .border_t_1()
            .border_color(colors.border)
            .text_size(px(11.))
            .min_h(px(24.))
            .text_color(if self.status_is_error {
                colors.danger
            } else {
                colors.success
            })
            .child(self.status.clone())
    }

    fn render_characters(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = crate::theme::colors(cx);
        let characters = self.core.read(cx).get_characters().unwrap_or_default();

        let list = div()
            .id("ws-char-list")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.char_scroll)
            .child(div().flex().flex_col().gap_1().p_2().w_full().children(
                if characters.is_empty() {
                    vec![
                        div()
                            .text_size(px(12.))
                            .text_color(colors.muted_foreground)
                            .child("暂无角色，可在下方新增")
                            .into_any_element(),
                    ]
                } else {
                    characters
                        .iter()
                        .map(|c| {
                            let selected = self.selected_char_id == Some(c.id);
                            let cid = c.id;
                            let mut meta = Vec::new();
                            if !c.aliases.is_empty() {
                                meta.push(format!("别名：{}", join_list(&c.aliases)));
                            }
                            if !c.traits.is_empty() {
                                meta.push(format!("特征：{}", join_list(&c.traits)));
                            }
                            div()
                                .id(("char-row", c.id))
                                .w_full()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .px_2()
                                .py_1p5()
                                .rounded_md()
                                .border_1()
                                .border_color(if selected {
                                    colors.primary
                                } else {
                                    colors.border
                                })
                                .bg(if selected {
                                    colors.accent
                                } else {
                                    colors.secondary
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.select_character(cid, window, cx);
                                }))
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .min_w_0()
                                                .flex_1()
                                                .truncate()
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_size(px(12.))
                                                .child(format!("{} (#{})", c.name, c.id)),
                                        )
                                        .child(
                                            Button::new(("del-char", cid))
                                                .label("删除")
                                                .xsmall()
                                                .ghost()
                                                .compact()
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        cx.stop_propagation();
                                                        this.delete_character(cid, window, cx);
                                                    },
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(11.))
                                        .text_color(colors.muted_foreground)
                                        .child(if c.description.is_empty() {
                                            "（无简介）".to_string()
                                        } else {
                                            c.description.clone()
                                        }),
                                )
                                .when(!meta.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(10.5))
                                            .text_color(colors.muted_foreground)
                                            .child(meta.join("  |  ")),
                                    )
                                })
                                .into_any_element()
                        })
                        .collect()
                },
            ));

        let form = div()
            .flex_shrink_0()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .border_t_1()
            .border_color(colors.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(match self.selected_char_id {
                                Some(id) => format!("编辑角色 #{id}"),
                                None => "角色表单".to_string(),
                            }),
                    )
                    .child(
                        Button::new("clear-char-form")
                            .label("清空表单")
                            .xsmall()
                            .ghost()
                            .compact()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.clear_char_form(window, cx);
                            })),
                    ),
            )
            .child(field_label("名称", colors.muted_foreground))
            .child(Input::new(&self.char_name).w_full().h(px(28.)))
            .child(field_label("简介", colors.muted_foreground))
            .child(Textarea::new(&self.char_desc).w_full().h(px(46.)))
            .child(field_label("别名（逗号分隔）", colors.muted_foreground))
            .child(Input::new(&self.char_aliases).w_full().h(px(28.)))
            .child(field_label("性格特征（逗号分隔）", colors.muted_foreground))
            .child(Input::new(&self.char_traits).w_full().h(px(28.)))
            .child(field_label("备注", colors.muted_foreground))
            .child(Textarea::new(&self.char_notes).w_full().h(px(46.)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .pt_1()
                    .child(
                        Button::new("add-char")
                            .label("新增角色")
                            .small()
                            .primary()
                            .compact()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save_new_character(window, cx);
                            })),
                    )
                    .when_some(self.selected_char_id, |row, id| {
                        row.child(
                            Button::new("save-char")
                                .label("保存选中")
                                .small()
                                .secondary()
                                .compact()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.save_selected_character(window, cx);
                                })),
                        )
                        .child(
                            Button::new("del-selected-char")
                                .label("删除选中")
                                .small()
                                .danger()
                                .compact()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.delete_character(id, window, cx);
                                })),
                        )
                    }),
            );

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .child(list)
            .child(form)
    }
}

impl WorkspacePanel {
    fn render_relationships(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = crate::theme::colors(cx);
        let core = self.core.read(cx);
        let characters = core.get_characters().unwrap_or_default();
        let relationships = core.get_relationships().unwrap_or_default();

        let name_of = |id: usize| -> String {
            characters
                .iter()
                .find(|c| c.id == id)
                .map(|c| c.name.clone())
                .unwrap_or_else(|| format!("#{id}"))
        };

        let id_hint = if characters.is_empty() {
            "尚无角色，请先在「角色」页新增".to_string()
        } else {
            characters
                .iter()
                .map(|c| format!("{}: {}", c.id, c.name))
                .collect::<Vec<_>>()
                .join("   ")
        };

        let list = div()
            .id("ws-rel-list")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.rel_scroll)
            .child(div().flex().flex_col().gap_1().p_2().w_full().children(
                if relationships.is_empty() {
                    vec![
                        div()
                            .text_size(px(12.))
                            .text_color(colors.muted_foreground)
                            .child("暂无关系，可在下方新增")
                            .into_any_element(),
                    ]
                } else {
                    relationships
                        .iter()
                        .map(|r| {
                            let rid = r.id;
                            let selected = self.selected_rel_id == Some(rid);
                            div()
                                .id(("rel-row", rid))
                                .w_full()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .px_2()
                                .py_1p5()
                                .rounded_md()
                                .border_1()
                                .border_color(if selected {
                                    colors.primary
                                } else {
                                    colors.border
                                })
                                .bg(if selected {
                                    colors.accent
                                } else {
                                    colors.secondary
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.select_relationship(rid, window, cx);
                                }))
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(12.))
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .child(format!(
                                                    "{} → {} → {}",
                                                    name_of(r.character_a_id),
                                                    r.relationship_type,
                                                    name_of(r.character_b_id)
                                                )),
                                        )
                                        .child(
                                            Button::new(("del-rel", rid))
                                                .label("删除")
                                                .xsmall()
                                                .ghost()
                                                .compact()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.delete_relationship(rid, cx);
                                                })),
                                        ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .line_clamp(2)
                                        .text_size(px(11.))
                                        .text_color(colors.muted_foreground)
                                        .child(r.description.clone()),
                                )
                                .into_any_element()
                        })
                        .collect()
                },
            ));

        let form = div()
            .flex_shrink_0()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .border_t_1()
            .border_color(colors.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(match self.selected_rel_id {
                                Some(id) => format!("编辑关系 #{id}"),
                                None => "关系表单".to_string(),
                            }),
                    )
                    .child(
                        Button::new("clear-rel-form")
                            .label("清空选择")
                            .xsmall()
                            .ghost()
                            .compact()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.selected_rel_id = None;
                                this.rel_type
                                    .update(cx, |s, cx| s.set_value("", window, cx));
                                this.rel_desc
                                    .update(cx, |s, cx| s.set_value("", window, cx));
                                cx.notify();
                            })),
                    ),
            )
            .child(field_label(
                "现有角色 ID（点击上方列表可填入）",
                colors.muted_foreground,
            ))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .line_clamp(2)
                    .text_size(px(10.5))
                    .text_color(colors.muted_foreground)
                    .child(id_hint),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(field_label("角色A ID", colors.muted_foreground))
                            .child(Input::new(&self.rel_a).w_full().h(px(28.))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(field_label("角色B ID", colors.muted_foreground))
                            .child(Input::new(&self.rel_b).w_full().h(px(28.))),
                    ),
            )
            .child(field_label("关系类型", colors.muted_foreground))
            .child(Input::new(&self.rel_type).w_full().h(px(28.)))
            .child(field_label("描述", colors.muted_foreground))
            .child(Textarea::new(&self.rel_desc).w_full().h(px(46.)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .pt_1()
                    .child(
                        Button::new("add-rel")
                            .label("新增关系")
                            .small()
                            .primary()
                            .compact()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.add_relationship_now(cx);
                            })),
                    )
                    .child(
                        Button::new("save-rel")
                            .label("保存选中")
                            .small()
                            .secondary()
                            .compact()
                            .disabled(self.selected_rel_id.is_none())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.save_relationship_now(cx);
                            })),
                    ),
            );

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .child(list)
            .child(form)
    }

    fn render_kv(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = crate::theme::colors(cx);
        let filter = input_value(&self.kv_search, cx).to_lowercase();
        let entries: Vec<_> = self
            .core
            .read(cx)
            .get_kv_store()
            .unwrap_or_default()
            .into_iter()
            .filter(|e| {
                filter.is_empty()
                    || e.key.to_lowercase().contains(&filter)
                    || e.category.to_lowercase().contains(&filter)
                    || e.value.to_lowercase().contains(&filter)
            })
            .collect();

        let list = div()
            .id("ws-kv-list")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.kv_scroll)
            .child(div().flex().flex_col().gap_1().p_2().w_full().children(
                if entries.is_empty() {
                    vec![
                        div()
                            .text_size(px(12.))
                            .text_color(colors.muted_foreground)
                            .child(if filter.is_empty() {
                                "暂无键值条目"
                            } else {
                                "没有匹配的键值条目"
                            })
                            .into_any_element(),
                    ]
                } else {
                    entries
                        .iter()
                        .map(|e| {
                            let key = e.key.clone();
                            let key_for_del = e.key.clone();
                            let selected = self.selected_kv_key.as_deref() == Some(e.key.as_str());
                            div()
                                .id(format!("kv-row-{}", e.key))
                                .w_full()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .px_2()
                                .py_1p5()
                                .rounded_md()
                                .border_1()
                                .border_color(if selected {
                                    colors.primary
                                } else {
                                    colors.border
                                })
                                .bg(if selected {
                                    colors.accent
                                } else {
                                    colors.secondary
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.select_kv(&key, window, cx);
                                }))
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(12.))
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .child(format!(
                                                    "[{}] {} = {}",
                                                    if e.category.is_empty() {
                                                        "未分类"
                                                    } else {
                                                        e.category.as_str()
                                                    },
                                                    e.key,
                                                    truncate_chars(&e.value, 40)
                                                )),
                                        )
                                        .child(
                                            Button::new(format!("del-kv-{}", e.key))
                                                .label("删除")
                                                .xsmall()
                                                .ghost()
                                                .compact()
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        cx.stop_propagation();
                                                        this.delete_kv_entry(
                                                            &key_for_del,
                                                            window,
                                                            cx,
                                                        );
                                                    },
                                                )),
                                        ),
                                )
                                .when(!e.notes.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(11.))
                                            .text_color(colors.muted_foreground)
                                            .child(e.notes.clone()),
                                    )
                                })
                                .into_any_element()
                        })
                        .collect()
                },
            ));

        let form = div()
            .flex_shrink_0()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .border_t_1()
            .border_color(colors.border)
            .child(field_label("键 key", colors.muted_foreground))
            .child(Input::new(&self.kv_key).w_full().h(px(28.)))
            .child(field_label("分类 category", colors.muted_foreground))
            .child(Input::new(&self.kv_cat).w_full().h(px(28.)))
            .child(field_label("值 value", colors.muted_foreground))
            .child(Textarea::new(&self.kv_val).w_full().h(px(46.)))
            .child(field_label("备注 notes", colors.muted_foreground))
            .child(Textarea::new(&self.kv_notes).w_full().h(px(46.)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .pt_1()
                    .child(
                        Button::new("save-kv")
                            .label("保存 / 新增键值")
                            .small()
                            .primary()
                            .compact()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save_kv(window, cx);
                            })),
                    )
                    .when_some(self.selected_kv_key.clone(), |row, key| {
                        row.child(
                            Button::new("del-selected-kv")
                                .label("删除")
                                .small()
                                .danger()
                                .compact()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.delete_kv_entry(&key, window, cx);
                                })),
                        )
                    }),
            );

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .child(
                div()
                    .flex_shrink_0()
                    .p_2()
                    .pb_0()
                    .w_full()
                    .child(Input::new(&self.kv_search).w_full().h(px(28.))),
            )
            .child(list)
            .child(form)
    }
}

impl Render for WorkspacePanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = crate::theme::colors(cx);
        let active_tab = self.tab;
        div()
            .flex()
            .flex_col()
            .w_full()
            .h_full()
            .min_w_0()
            .min_h_0()
            .font_family(SharedString::from(crate::theme::FONT_FAMILY))
            .text_color(colors.foreground)
            .bg(colors.background)
            .child(
                div()
                    .flex_shrink_0()
                    .w_full()
                    .flex()
                    .flex_row()
                    .gap_1()
                    .p_2()
                    .border_b_1()
                    .border_color(colors.border)
                    .children(TAB_LABELS.into_iter().enumerate().map(|(i, label)| {
                        let btn = Button::new(("ws-tab", i))
                            .label(label)
                            .small()
                            .compact()
                            .toggled(active_tab == i)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.tab = i;
                                cx.notify();
                            }));
                        if active_tab == i {
                            btn.primary()
                        } else {
                            btn.outline()
                        }
                    })),
            )
            .child(match self.tab {
                0 => self.render_characters(cx).into_any_element(),
                1 => self.render_relationships(cx).into_any_element(),
                _ => self.render_kv(cx).into_any_element(),
            })
            .child(self.render_status(cx))
    }
}

pub struct SessionPanel {
    core: Entity<AppCore>,
    show_compressed: bool,
    confirm_clear: bool,
    summary_input: Entity<TextareaState>,
    editing_msg_id: Option<usize>,
    edit_textarea: Entity<TextareaState>,
    scroll: ScrollHandle,
    status: SharedString,
    status_is_error: bool,
    _subscriptions: Vec<Subscription>,
}

impl SessionPanel {
    pub fn new(core: Entity<AppCore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let summary_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("输入前序对话的摘要，压缩后原消息将默认折叠")
                .rows(2)
        });
        let edit_textarea = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("编辑消息内容")
                .rows(3)
        });
        let subscriptions = vec![cx.observe(&core, |_this, _core, cx| cx.notify())];
        Self {
            core,
            show_compressed: false,
            confirm_clear: false,
            summary_input,
            editing_msg_id: None,
            edit_textarea,
            scroll: ScrollHandle::new(),
            status: SharedString::default(),
            status_is_error: false,
            _subscriptions: subscriptions,
        }
    }

    fn set_status(&mut self, msg: impl Into<SharedString>, is_error: bool, cx: &mut Context<Self>) {
        self.status = msg.into();
        self.status_is_error = is_error;
        cx.notify();
    }

    fn start_edit_message(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        let content = self.core.read(cx).get_session().ok().and_then(|s| {
            s.messages
                .into_iter()
                .find(|m| m.id == id)
                .map(|m| m.content)
        });
        if let Some(content) = content {
            self.edit_textarea
                .update(cx, |s, cx| s.set_value(content, window, cx));
            self.editing_msg_id = Some(id);
        }
        cx.notify();
    }

    fn save_message_edit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.editing_msg_id else {
            self.set_status("当前没有正在编辑的消息", true, cx);
            return;
        };
        let content = textarea_value(&self.edit_textarea, cx);
        let result = self.core.update(cx, |core, cx| {
            let res = core.edit_session_message(id, content);
            cx.notify();
            res
        });
        match result {
            Ok(()) => {
                self.editing_msg_id = None;
                self.set_status(format!("已修改消息 #{id}"), false, cx);
            }
            Err(e) => self.set_status(format!("修改消息失败：{e}"), true, cx),
        }
    }

    fn cancel_message_edit(&mut self, cx: &mut Context<Self>) {
        self.editing_msg_id = None;
        cx.notify();
    }

    fn delete_message(&mut self, id: usize, cx: &mut Context<Self>) {
        let result = self.core.update(cx, |core, cx| {
            let res = core.delete_session_message(id);
            cx.notify();
            res
        });
        match result {
            Ok(_) => {
                if self.editing_msg_id == Some(id) {
                    self.editing_msg_id = None;
                }
                self.set_status(format!("已删除消息 #{id}"), false, cx);
            }
            Err(e) => self.set_status(format!("删除消息失败：{e}"), true, cx),
        }
    }

    fn clear_session_now(&mut self, cx: &mut Context<Self>) {
        let result = self.core.update(cx, |core, cx| {
            let res = core.clear_session();
            cx.notify();
            res
        });
        self.confirm_clear = false;
        match result {
            Ok(()) => {
                self.editing_msg_id = None;
                self.set_status("已清空会话", false, cx);
            }
            Err(e) => self.set_status(format!("清空会话失败：{e}"), true, cx),
        }
    }

    fn compress_session_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let summary = textarea_value(&self.summary_input, cx);
        if summary.trim().is_empty() {
            self.set_status("摘要内容不能为空，无法压缩会话", true, cx);
            return;
        }
        let result = self.core.update(cx, |core, cx| {
            let res = core.compress_session(summary);
            cx.notify();
            res
        });
        match result {
            Ok(()) => {
                self.summary_input
                    .update(cx, |s, cx| s.set_value("", window, cx));
                self.set_status("会话已压缩，摘要已保存", false, cx);
            }
            Err(e) => self.set_status(format!("压缩会话失败：{e}"), true, cx),
        }
    }

    fn render_message(&self, msg: &SessionMessage, cx: &mut Context<Self>) -> gpui::AnyElement {
        let colors = crate::theme::colors(cx);
        let id = msg.id;
        let (role_label, role_color) = match msg.role.as_str() {
            "user" => ("You", colors.primary),
            "assistant" => ("Agent", colors.success),
            "tool" => ("Tool", colors.warning),
            "system" => ("System", colors.muted_foreground),
            _ => ("Msg", colors.muted_foreground),
        };
        let editing = self.editing_msg_id == Some(id);

        let mut header = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .min_w_0()
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(11.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(role_color)
                    .child(role_label),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(10.5))
                    .text_color(colors.muted_foreground)
                    .child(format!("#{id}")),
            );

        if let Some(tid) = &msg.tool_call_id {
            header = header.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(10.))
                    .text_color(colors.muted_foreground)
                    .child(format!("call: {}", truncate_chars(tid, 12))),
            );
        }
        if msg.compressed {
            header = header.child(
                div()
                    .flex_shrink_0()
                    .px_1()
                    .rounded_sm()
                    .bg(colors.muted)
                    .text_size(px(10.))
                    .text_color(colors.muted_foreground)
                    .child("已压缩"),
            );
        }
        header = header
            .child(div().flex_1())
            .child(
                Button::new(("edit-msg", id))
                    .label("编辑")
                    .xsmall()
                    .ghost()
                    .compact()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.start_edit_message(id, window, cx);
                    })),
            )
            .child(
                Button::new(("del-msg", id))
                    .label("删除")
                    .xsmall()
                    .ghost()
                    .compact()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.delete_message(id, cx);
                    })),
            );

        let mut card = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(if msg.compressed {
                colors.border
            } else if editing {
                colors.primary
            } else {
                colors.border
            })
            .bg(if msg.role == "user" {
                colors.secondary
            } else {
                colors.background
            })
            .child(header);

        if editing {
            card = card
                .child(Textarea::new(&self.edit_textarea).w_full().h(px(80.)))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .child(
                            Button::new(("save-msg", id))
                                .label("保存修改")
                                .xsmall()
                                .primary()
                                .compact()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.save_message_edit(window, cx);
                                })),
                        )
                        .child(
                            Button::new(("cancel-msg", id))
                                .label("取消")
                                .xsmall()
                                .secondary()
                                .compact()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_message_edit(cx);
                                })),
                        ),
                );
        } else if !msg.content.is_empty() {
            card = card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .line_clamp(12)
                    .text_size(px(12.5))
                    .text_color(colors.foreground)
                    .child(msg.content.clone()),
            );
        } else if msg.tool_calls.as_ref().is_none_or(|t| t.is_empty()) {
            card = card.child(
                div()
                    .w_full()
                    .text_size(px(11.5))
                    .text_color(colors.muted_foreground)
                    .child("（空消息）"),
            );
        }

        if let Some(calls) = &msg.tool_calls {
            for (idx, tc) in calls.iter().enumerate() {
                let status_text = match tc.status {
                    ToolCallStatus::Pending => "待确认",
                    ToolCallStatus::Confirmed => "已确认",
                    ToolCallStatus::Executed => "已执行",
                    ToolCallStatus::Failed => "失败",
                    ToolCallStatus::Cancelled => "已取消",
                };
                let args = serde_json::to_string(&tc.arguments).unwrap_or_default();
                card = card.child(
                    div()
                        .id(("tc-row", id * 1024 + idx))
                        .w_full()
                        .min_w_0()
                        .line_clamp(2)
                        .text_size(px(11.))
                        .text_color(colors.muted_foreground)
                        .child(format!(
                            "{} [{}] {}",
                            tc.tool_name,
                            status_text,
                            truncate_chars(&args, 200)
                        )),
                );
            }
        }

        card.into_any_element()
    }
}

impl Render for SessionPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = crate::theme::colors(cx);
        let session = self.core.read(cx).get_session().ok();
        let (summary, cutoff, total_msgs, visible_msgs) = match &session {
            Some(s) => {
                let visible = s
                    .messages
                    .iter()
                    .filter(|m| self.show_compressed || !m.compressed)
                    .count();
                (
                    s.summary.clone(),
                    s.summary_cutoff_id,
                    s.messages.len(),
                    visible,
                )
            }
            None => (None, None, 0, 0),
        };

        let mut clear_controls = div().flex().flex_row().items_center().gap_1();
        if self.confirm_clear {
            clear_controls = clear_controls
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(colors.danger)
                        .child("确认清空？"),
                )
                .child(
                    Button::new("confirm-clear-session")
                        .label("确认")
                        .xsmall()
                        .danger()
                        .compact()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.clear_session_now(cx);
                        })),
                )
                .child(
                    Button::new("cancel-clear-session")
                        .label("取消")
                        .xsmall()
                        .ghost()
                        .compact()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm_clear = false;
                            cx.notify();
                        })),
                );
        } else {
            clear_controls = clear_controls.child(
                Button::new("clear-session")
                    .label("清空会话")
                    .xsmall()
                    .outline()
                    .compact()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.confirm_clear = true;
                        cx.notify();
                    })),
            );
        }

        let messages: Vec<gpui::AnyElement> = match &session {
            Some(s) => {
                let filtered: Vec<&SessionMessage> = s
                    .messages
                    .iter()
                    .filter(|m| self.show_compressed || !m.compressed)
                    .collect();
                if filtered.is_empty() {
                    vec![
                        div()
                            .p_3()
                            .text_size(px(12.))
                            .text_color(colors.muted_foreground)
                            .child("暂无会话消息")
                            .into_any_element(),
                    ]
                } else {
                    filtered
                        .into_iter()
                        .map(|m| self.render_message(m, cx))
                        .collect()
                }
            }
            None => vec![
                div()
                    .p_3()
                    .text_size(px(12.))
                    .text_color(colors.muted_foreground)
                    .child("当前未打开笔记本，无法读取会话")
                    .into_any_element(),
            ],
        };

        div()
            .flex()
            .flex_col()
            .w_full()
            .h_full()
            .min_w_0()
            .min_h_0()
            .font_family(SharedString::from(crate::theme::FONT_FAMILY))
            .text_color(colors.foreground)
            .bg(colors.background)
            .child(
                div()
                    .flex_shrink_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .p_2()
                    .border_b_1()
                    .border_color(colors.border)
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_1p5()
                                    .min_w_0()
                                    .child(
                                        Button::new("toggle-compressed")
                                            .label("显示已压缩")
                                            .xsmall()
                                            .compact()
                                            .toggled(self.show_compressed)
                                            .when(self.show_compressed, |b| b.primary())
                                            .when(!self.show_compressed, |b| b.outline())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.show_compressed = !this.show_compressed;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(colors.muted_foreground)
                                            .child(format!("{visible_msgs}/{total_msgs} 条")),
                                    ),
                            )
                            .child(clear_controls),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .gap_2()
                            .items_end()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Textarea::new(&self.summary_input).w_full().h(px(50.))),
                            )
                            .child(
                                Button::new("compress-session")
                                    .label("压缩会话")
                                    .small()
                                    .primary()
                                    .compact()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.compress_session_now(window, cx);
                                    })),
                            ),
                    )
                    .when_some(summary, |col, s| {
                        col.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .p_2()
                                .rounded_md()
                                .bg(colors.accent)
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(colors.primary)
                                        .child(match cutoff {
                                            Some(c) => format!("会话摘要（已压缩至 #{c}）"),
                                            None => "会话摘要".to_string(),
                                        }),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .line_clamp(6)
                                        .text_size(px(11.5))
                                        .child(s),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .id("session-msg-list")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .p_2()
                            .w_full()
                            .children(messages),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .w_full()
                    .px_3()
                    .py_1()
                    .border_t_1()
                    .border_color(colors.border)
                    .text_size(px(11.))
                    .min_h(px(24.))
                    .text_color(if self.status_is_error {
                        colors.danger
                    } else {
                        colors.success
                    })
                    .child(self.status.clone()),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{SessionPanel, WorkspacePanel};
    use gpui::{AppContext as _, TestAppContext};
    use safe_writing_core::AppCore;
    use safe_writing_core::agent::session::{ToolCall, ToolCallStatus};
    use safe_writing_core::config::Config;

    fn setup_app(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::apply_theme("dark", cx);
        });
    }

    fn make_core() -> (AppCore, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let config = Config {
            data_dir: dir.path().to_string_lossy().into_owned(),
            theme: "dark".to_string(),
            font_size: 18.0,
            ..Default::default()
        };
        let config_path = dir.path().join("config.toml");
        let mut core = AppCore::with_config_path(config, config_path);
        core.create_file("nb", "pw").unwrap();
        core.open_and_decrypt("nb", "pw").unwrap();
        (core, dir)
    }

    fn draw_ws(vcx: &mut gpui::VisualTestContext) {
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            let _ = window.draw(cx);
            window.simulate_next_frame(cx);
        });
    }

    fn draw_sess(vcx: &mut gpui::VisualTestContext) {
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            let _ = window.draw(cx);
            window.simulate_next_frame(cx);
        });
    }

    #[gpui::test]
    fn workspace_character_crud_and_form_population(cx: &mut TestAppContext) {
        setup_app(cx);
        let (app_core, _dir) = make_core();
        let core = cx.new(|_| app_core);
        let core_for_assert = core.clone();
        let (view, vcx) = cx.add_window_view(|window, cx| WorkspacePanel::new(core, window, cx));
        draw_ws(&mut *vcx);

        vcx.update(|window, cx| {
            view.update(cx, |panel, cx| {
                panel.save_new_character(window, cx);
                assert!(panel.status_is_error, "empty name must fail");
            });
        });
        assert!(vcx.update(|_, cx| {
            core_for_assert
                .read(cx)
                .get_characters()
                .unwrap()
                .is_empty()
        }));

        vcx.update(|window, cx| {
            view.update(cx, |panel, cx| {
                panel
                    .char_name
                    .update(cx, |s, cx| s.set_value("林晚", window, cx));
                panel
                    .char_desc
                    .update(cx, |s, cx| s.set_value("寻找手稿的记者", window, cx));
                panel
                    .char_aliases
                    .update(cx, |s, cx| s.set_value("小晚， 阿林 , , ", window, cx));
                panel
                    .char_traits
                    .update(cx, |s, cx| s.set_value("谨慎, 固执", window, cx));
                panel
                    .char_notes
                    .update(cx, |s, cx| s.set_value("怕黑", window, cx));
                panel.save_new_character(window, cx);
                assert!(!panel.status_is_error, "status: {}", panel.status);
            });
        });

        let chars = vcx.update(|_, cx| core_for_assert.read(cx).get_characters().unwrap());
        assert_eq!(chars.len(), 1);
        assert_eq!(chars[0].aliases, vec!["小晚", "阿林"]);
        assert_eq!(chars[0].traits, vec!["谨慎", "固执"]);
        assert_eq!(chars[0].notes, "怕黑");
        let cid = chars[0].id;

        vcx.update(|window, cx| {
            view.update(cx, |panel, cx| {
                assert!(panel.selected_char_id.is_none());
                panel.select_character(cid, window, cx);
                assert_eq!(panel.selected_char_id, Some(cid));
                assert_eq!(panel.char_name.read(cx).value().as_ref(), "林晚");
                assert_eq!(panel.char_aliases.read(cx).value().as_ref(), "小晚, 阿林");
            });
        });
        draw_ws(&mut *vcx);

        vcx.update(|window, cx| {
            view.update(cx, |panel, cx| {
                panel
                    .char_name
                    .update(cx, |s, cx| s.set_value("林晚秋", window, cx));
                panel.save_selected_character(window, cx);
                assert!(!panel.status_is_error);
                panel.tab = 1;
                cx.notify();
            });
        });
        draw_ws(&mut *vcx);
        assert_eq!(
            vcx.update(
                |_, cx| core_for_assert.read(cx).get_characters().unwrap()[0]
                    .name
                    .clone()
            ),
            "林晚秋"
        );

        vcx.update(|window, cx| {
            view.update(cx, |panel, cx| {
                panel.tab = 0;
                panel.delete_character(cid, window, cx);
                assert!(panel.selected_char_id.is_none());
                assert_eq!(panel.char_name.read(cx).value().as_ref(), "");
            });
        });
        draw_ws(&mut *vcx);
        assert!(vcx.update(|_, cx| {
            core_for_assert
                .read(cx)
                .get_characters()
                .unwrap()
                .is_empty()
        }));
    }

    #[gpui::test]
    fn workspace_relationship_crud_and_validation(cx: &mut TestAppContext) {
        setup_app(cx);
        let (mut app_core, _dir) = make_core();
        let a = app_core.add_character("甲", "").unwrap().id;
        let b = app_core.add_character("乙", "").unwrap().id;
        let core = cx.new(|_| app_core);
        let core_for_assert = core.clone();
        let (view, vcx) = cx.add_window_view(|window, cx| WorkspacePanel::new(core, window, cx));

        vcx.update(|window, cx| {
            view.update(cx, |panel, cx| {
                panel.tab = 1;
                panel
                    .rel_a
                    .update(cx, |s, cx| s.set_value("abc", window, cx));
                panel
                    .rel_b
                    .update(cx, |s, cx| s.set_value(b.to_string(), window, cx));
                panel
                    .rel_type
                    .update(cx, |s, cx| s.set_value("师徒", window, cx));
                panel.add_relationship_now(cx);
                assert!(panel.status_is_error);
                assert!(panel.status.contains("数字"));
            });
        });
        draw_ws(&mut *vcx);

        vcx.update(|window, cx| {
            view.update(cx, |panel, cx| {
                panel
                    .rel_a
                    .update(cx, |s, cx| s.set_value("99999", window, cx));
                panel.add_relationship_now(cx);
                assert!(panel.status_is_error, "missing character must fail");
            });
        });
        assert!(vcx.update(|_, cx| {
            core_for_assert
                .read(cx)
                .get_relationships()
                .unwrap()
                .is_empty()
        }));

        let _rel_id = vcx.update(|window, cx| {
            view.update(cx, |panel, cx| {
                panel
                    .rel_a
                    .update(cx, |s, cx| s.set_value(a.to_string(), window, cx));
                panel
                    .rel_b
                    .update(cx, |s, cx| s.set_value(b.to_string(), window, cx));
                panel
                    .rel_type
                    .update(cx, |s, cx| s.set_value("同盟", window, cx));
                panel
                    .rel_desc
                    .update(cx, |s, cx| s.set_value("共同守秘", window, cx));
                panel.add_relationship_now(cx);
                assert!(!panel.status_is_error, "status: {}", panel.status);
                panel.selected_rel_id.unwrap()
            })
        });
        draw_ws(&mut *vcx);

        let rels = vcx.update(|_, cx| core_for_assert.read(cx).get_relationships().unwrap());
        assert_eq!(rels.len(), 1);
        let rid = rels[0].id;

        vcx.update(|window, cx| {
            view.update(cx, |panel, cx| {
                panel.select_relationship(rid, window, cx);
                assert_eq!(panel.rel_type.read(cx).value().as_ref(), "同盟");
                panel
                    .rel_type
                    .update(cx, |s, cx| s.set_value("敌对", window, cx));
                panel.save_relationship_now(cx);
                assert!(!panel.status_is_error);
            });
        });
        assert_eq!(
            vcx.update(
                |_, cx| core_for_assert.read(cx).get_relationships().unwrap()[0]
                    .relationship_type
                    .clone()
            ),
            "敌对"
        );
        draw_ws(&mut *vcx);

        vcx.update(|_, cx| {
            view.update(cx, |panel, cx| {
                panel.delete_relationship(rid, cx);
                assert!(panel.selected_rel_id.is_none());
            });
        });
        assert!(vcx.update(|_, cx| {
            core_for_assert
                .read(cx)
                .get_relationships()
                .unwrap()
                .is_empty()
        }));
    }

    #[gpui::test]
    fn workspace_kv_rename_filter_and_delete(cx: &mut TestAppContext) {
        setup_app(cx);
        let (app_core, _dir) = make_core();
        let core = cx.new(|_| app_core);
        let core_for_assert = core.clone();
        let (view, vcx) = cx.add_window_view(|window, cx| WorkspacePanel::new(core, window, cx));

        vcx.update(|window, cx| {
            view.update(cx, |panel, cx| {
                panel.tab = 2;
                panel
                    .kv_key
                    .update(cx, |s, cx| s.set_value("城门", window, cx));
                panel
                    .kv_cat
                    .update(cx, |s, cx| s.set_value("地点", window, cx));
                panel
                    .kv_val
                    .update(cx, |s, cx| s.set_value("北境要塞", window, cx));
                panel.save_kv(window, cx);
                assert!(!panel.status_is_error);
                assert_eq!(panel.selected_kv_key.as_deref(), Some("城门"));

                panel.select_kv("城门", window, cx);
                panel
                    .kv_key
                    .update(cx, |s, cx| s.set_value("东门", window, cx));
                panel.save_kv(window, cx);
                assert!(!panel.status_is_error);
                assert_eq!(panel.selected_kv_key.as_deref(), Some("东门"));
            });
        });
        draw_ws(&mut *vcx);

        let entries = vcx.update(|_, cx| core_for_assert.read(cx).get_kv_store().unwrap());
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].key, "东门");
        assert_eq!(entries[0].value, "北境要塞");

        vcx.update(|window, cx| {
            view.update(cx, |panel, cx| {
                panel
                    .kv_search
                    .update(cx, |s, cx| s.set_value("城门", window, cx));
                cx.notify();
            });
        });
        vcx.run_until_parked();
        draw_ws(&mut *vcx);

        vcx.update(|window, cx| {
            view.update(cx, |panel, cx| {
                panel.delete_kv_entry("东门", window, cx);
                assert!(panel.selected_kv_key.is_none());
            });
        });
        draw_ws(&mut *vcx);
        assert!(vcx.update(|_, cx| core_for_assert.read(cx).get_kv_store().unwrap().is_empty()));
    }

    #[gpui::test]
    fn session_message_edit_compress_clear_and_render(cx: &mut TestAppContext) {
        setup_app(cx);
        let (mut app_core, _dir) = make_core();
        {
            let session = &mut app_core.current_session.as_mut().unwrap().plaintext.session;
            session.add_user_message("去北门看看".to_string());
            session.add_assistant_message(
                "".to_string(),
                Some(vec![ToolCall {
                    id: "call-abc123".to_string(),
                    tool_name: "lookup".to_string(),
                    arguments: serde_json::json!({"place": "北门"}),
                    status: ToolCallStatus::Executed,
                }]),
            );
            session.add_tool_result("call-abc123".to_string(), "北门戒备森严".to_string());
        }
        let core = cx.new(|_| app_core);
        let core_for_assert = core.clone();
        let (view, vcx) = cx.add_window_view(|window, cx| SessionPanel::new(core, window, cx));
        draw_sess(&mut *vcx);

        let first_id =
            vcx.update(|_, cx| core_for_assert.read(cx).get_session().unwrap().messages[0].id);

        vcx.update(|window, cx| {
            view.update(cx, |panel, cx| {
                panel.start_edit_message(first_id, window, cx);
                assert_eq!(panel.editing_msg_id, Some(first_id));
                panel
                    .edit_textarea
                    .update(cx, |s, cx| s.set_value("改道南门", window, cx));
                panel.save_message_edit(window, cx);
                assert!(panel.editing_msg_id.is_none());
                assert!(!panel.status_is_error);
            });
        });
        assert_eq!(
            vcx.update(
                |_, cx| core_for_assert.read(cx).get_session().unwrap().messages[0]
                    .content
                    .clone()
            ),
            "改道南门"
        );
        draw_sess(&mut *vcx);

        vcx.update(|window, cx| {
            view.update(cx, |panel, cx| {
                panel.compress_session_now(window, cx);
                assert!(panel.status_is_error, "empty summary must fail");

                panel.summary_input.update(cx, |s, cx| {
                    s.set_value("主角决定去北门探查".to_string(), window, cx)
                });
                panel.compress_session_now(window, cx);
                assert!(!panel.status_is_error, "status: {}", panel.status);
                assert_eq!(panel.summary_input.read(cx).value().as_ref(), "");
            });
        });

        let session = vcx.update(|_, cx| core_for_assert.read(cx).get_session().unwrap());
        assert_eq!(session.summary.as_deref(), Some("主角决定去北门探查"));
        assert!(session.messages.iter().all(|m| m.compressed));

        vcx.update(|window, cx| {
            view.update(cx, |panel, cx| {
                panel.show_compressed = true;
                panel.start_edit_message(first_id, window, cx);
                assert_eq!(panel.editing_msg_id, Some(first_id));
                panel.delete_message(first_id, cx);
                assert!(
                    panel.editing_msg_id.is_none(),
                    "deleting edited message clears edit mode"
                );
                cx.notify();
            });
        });
        draw_sess(&mut *vcx);

        vcx.update(|_, cx| {
            view.update(cx, |panel, cx| {
                panel.confirm_clear = true;
                panel.clear_session_now(cx);
                assert!(!panel.confirm_clear);
            });
        });
        draw_sess(&mut *vcx);
        let session = vcx.update(|_, cx| core_for_assert.read(cx).get_session().unwrap());
        assert!(session.messages.is_empty());
        assert!(session.summary.is_none());
    }
}
