use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
};
use safe_writing_core::{
    AppCore,
    agent::skills::{CustomSkill, get_builtin_skills},
    copilot::{CopilotSettings, get_default_system_prompt},
};

const SAVE_MESSAGE: &str = "AI 设置已保存并同步到 .ai 章节（Ctrl+S 落盘加密）";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AiSettingsEvent {
    Saved(String),
    Close,
}

pub struct AiSettingsPanel {
    core: Entity<AppCore>,
    background: Entity<TextareaState>,
    settings: Entity<TextareaState>,
    notes: Entity<TextareaState>,
    requirements: Entity<TextareaState>,
    writing_style: Entity<TextareaState>,
    custom_system_prompt: Entity<TextareaState>,
    skill_name: Entity<InputState>,
    skill_description: Entity<InputState>,
    skill_id: Entity<InputState>,
    skill_replaces: Entity<InputState>,
    skill_prompt_addition: Entity<TextareaState>,
    skill_first_message: Entity<TextareaState>,
    use_custom_prompt: bool,
    custom_skills: Vec<CustomSkill>,
    editing_skill: Option<usize>,
    form_dirty: bool,
    confirm_reset: bool,
    status: Option<String>,
    status_is_error: bool,
    builtin_skill_options: Vec<(String, String)>,
    scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl AiSettingsPanel {
    pub fn new(core: Entity<AppCore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let initial = core.read(cx).load_ai_settings().unwrap_or_default();
        let background = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("描述故事的时代、地理、世界背景与故事发生的上下文...")
                .rows(3)
                .default_value(initial.background.clone())
        });
        let settings = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("定义世界规则、魔法体系、科技水平、势力设定等...")
                .rows(3)
                .default_value(initial.settings.clone())
        });
        let notes = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("AI 必须记住或避免的关键事项、禁忌与伏笔提醒...")
                .rows(3)
                .default_value(initial.notes.clone())
        });
        let requirements = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("对输出的具体要求：篇幅长度、格式、视角、约束条件等...")
                .rows(3)
                .default_value(initial.requirements.clone())
        });
        let writing_style = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("偏好的写作风格、语气、叙事声音、修辞手法...")
                .rows(3)
                .default_value(initial.writing_style.clone())
        });
        let custom_system_prompt = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("输入自定义系统提示词（开启「使用自定义系统提示词」后生效）...")
                .rows(5)
                .default_value(initial.custom_system_prompt.clone())
        });

        let skill_name =
            cx.new(|cx| InputState::new(window, cx).placeholder("例如：世界观考据助手"));
        let skill_description = cx.new(|cx| {
            InputState::new(window, cx).placeholder("简要说明该技能的作用，供 AI 判断是否激活")
        });
        let skill_id = cx.new(|cx| InputState::new(window, cx).placeholder("留空自动生成唯一 ID"));
        let skill_replaces = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("可选：define_background / define_characters / ...")
        });
        let skill_prompt_addition = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("激活该技能时追加到系统提示词中的内容...")
                .rows(3)
        });
        let skill_first_message = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("激活该技能后 AI 主动发出的第一条消息...")
                .rows(2)
        });

        let mut subscriptions = Vec::new();
        let textareas = [
            &background,
            &settings,
            &notes,
            &requirements,
            &writing_style,
            &custom_system_prompt,
            &skill_prompt_addition,
            &skill_first_message,
        ];
        for entity in textareas {
            subscriptions.push(cx.subscribe(entity, |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.form_dirty = true;
                    cx.notify();
                }
            }));
        }
        let inputs = [&skill_name, &skill_description, &skill_id, &skill_replaces];
        for entity in inputs {
            subscriptions.push(cx.subscribe(entity, |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.form_dirty = true;
                    cx.notify();
                }
            }));
        }
        subscriptions.push(cx.observe(&core, |_this, _, cx| cx.notify()));

        Self {
            core,
            background,
            settings,
            notes,
            requirements,
            writing_style,
            custom_system_prompt,
            skill_name,
            skill_description,
            skill_id,
            skill_replaces,
            skill_prompt_addition,
            skill_first_message,
            use_custom_prompt: initial.use_custom_prompt,
            custom_skills: initial.custom_skills,
            editing_skill: None,
            form_dirty: false,
            confirm_reset: false,
            status: None,
            status_is_error: false,
            builtin_skill_options: get_builtin_skills()
                .into_iter()
                .map(|s| (s.id, s.name))
                .collect(),
            scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.form_dirty
    }

    pub fn set_use_custom_prompt(
        &mut self,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.use_custom_prompt = enabled;
        self.form_dirty = true;
        if enabled && self.custom_system_prompt.read(cx).value().trim().is_empty() {
            let default_prompt = get_default_system_prompt();
            self.custom_system_prompt.update(cx, |input, cx| {
                input.set_value(default_prompt, window, cx);
            });
        }
        cx.notify();
    }

    pub fn reload_from_core(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.core.read(cx).load_ai_settings() {
            Ok(settings) => {
                self.apply_settings(settings, window, cx);
                self.form_dirty = false;
                self.editing_skill = None;
                self.confirm_reset = false;
                self.status = Some("已从笔记本重新载入 AI 设置".to_string());
                self.status_is_error = false;
            }
            Err(err) => {
                self.status = Some(format!("重新载入失败（请先打开笔记本）: {err}"));
                self.status_is_error = true;
            }
        }
        cx.notify();
    }

    fn apply_settings(
        &mut self,
        settings: CopilotSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.background.update(cx, |i, cx| {
            i.set_value(settings.background.clone(), window, cx);
        });
        self.settings.update(cx, |i, cx| {
            i.set_value(settings.settings.clone(), window, cx);
        });
        self.notes.update(cx, |i, cx| {
            i.set_value(settings.notes.clone(), window, cx);
        });
        self.requirements.update(cx, |i, cx| {
            i.set_value(settings.requirements.clone(), window, cx);
        });
        self.writing_style.update(cx, |i, cx| {
            i.set_value(settings.writing_style.clone(), window, cx);
        });
        self.custom_system_prompt.update(cx, |i, cx| {
            i.set_value(settings.custom_system_prompt.clone(), window, cx);
        });
        self.use_custom_prompt = settings.use_custom_prompt;
        self.custom_skills = settings.custom_skills;
        self.clear_skill_form(window, cx);
    }

    fn clear_skill_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.skill_name
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.skill_description
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.skill_id
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.skill_replaces
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.skill_prompt_addition
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.skill_first_message
            .update(cx, |i, cx| i.set_value("", window, cx));
    }

    fn read_skill_form(&self, cx: &App) -> SkillFormValues {
        SkillFormValues {
            name: self.skill_name.read(cx).value().trim().to_string(),
            description: self.skill_description.read(cx).value().to_string(),
            id: self.skill_id.read(cx).value().trim().to_string(),
            replaces: self.skill_replaces.read(cx).value().trim().to_string(),
            prompt_addition: self.skill_prompt_addition.read(cx).value().to_string(),
            first_message: self.skill_first_message.read(cx).value().to_string(),
        }
    }

    fn unique_generated_id(&self, name: &str) -> String {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let slug: String = name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .take(16)
            .collect();
        let slug = if slug.is_empty() { "skill" } else { &slug };
        let base = format!("custom_{slug}_{nanos}");
        let mut candidate = base.clone();
        let mut suffix = 1u32;
        while self.custom_skills.iter().any(|s| s.id == candidate) {
            suffix += 1;
            candidate = format!("{base}_{suffix}");
        }
        candidate
    }

    pub fn add_skill_from_form(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let values = self.read_skill_form(cx);
        if values.name.is_empty() {
            self.status = Some("请填写技能名称".to_string());
            self.status_is_error = true;
            cx.notify();
            return false;
        }
        let id = if values.id.is_empty() {
            self.unique_generated_id(&values.name)
        } else {
            values.id.clone()
        };
        if self.custom_skills.iter().any(|s| s.id == id) {
            self.status = Some("该技能 ID 已存在，请修改 ID 或使用「更新选中技能」".to_string());
            self.status_is_error = true;
            cx.notify();
            return false;
        }
        let skill = values.into_skill(id);
        let name = skill.name.clone();
        self.custom_skills.push(skill);
        self.editing_skill = None;
        self.form_dirty = true;
        self.clear_skill_form(window, cx);
        self.status = Some(format!(
            "已添加技能「{name}」到列表（点击「保存 AI 设置」后生效）"
        ));
        self.status_is_error = false;
        cx.notify();
        true
    }

    pub fn update_selected_skill(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(index) = self.editing_skill.filter(|i| *i < self.custom_skills.len()) else {
            self.status = Some("请先在上方技能列表点击「编辑」选择要更新的技能".to_string());
            self.status_is_error = true;
            cx.notify();
            return false;
        };
        let values = self.read_skill_form(cx);
        if values.name.is_empty() {
            self.status = Some("请填写技能名称".to_string());
            self.status_is_error = true;
            cx.notify();
            return false;
        }
        let id = if values.id.is_empty() {
            self.custom_skills[index].id.clone()
        } else {
            values.id.clone()
        };
        if self
            .custom_skills
            .iter()
            .enumerate()
            .any(|(i, s)| i != index && s.id == id)
        {
            self.status = Some("该技能 ID 已被其他自定义技能占用".to_string());
            self.status_is_error = true;
            cx.notify();
            return false;
        }
        let skill = values.into_skill(id);
        let name = skill.name.clone();
        self.custom_skills[index] = skill;
        self.editing_skill = None;
        self.form_dirty = true;
        self.clear_skill_form(window, cx);
        self.status = Some(format!(
            "已更新技能「{name}」（点击「保存 AI 设置」后生效）"
        ));
        self.status_is_error = false;
        cx.notify();
        true
    }

    pub fn load_skill_into_form(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(skill) = self.custom_skills.get(index).cloned() else {
            return false;
        };
        self.set_skill_form_values(
            &skill.name,
            &skill.description,
            &skill.id,
            skill.replaces_builtin.as_deref().unwrap_or(""),
            &skill.system_prompt_addition,
            &skill.first_message,
            window,
            cx,
        );
        self.editing_skill = Some(index);
        self.status = Some(format!("正在编辑技能「{}」", skill.name));
        self.status_is_error = false;
        cx.notify();
        true
    }

    pub fn fill_builtin_override(
        &mut self,
        builtin_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(skill) = get_builtin_skills()
            .into_iter()
            .find(|s| s.id == builtin_id)
        else {
            return;
        };
        if let Some(existing_index) = self
            .custom_skills
            .iter()
            .position(|s| s.replaces_builtin.as_deref() == Some(skill.id.as_str()))
        {
            self.load_skill_into_form(existing_index, window, cx);
            return;
        }
        let override_id = format!("override_{}", skill.id);
        self.set_skill_form_values(
            &skill.name,
            &skill.description,
            &override_id,
            &skill.id,
            &skill.system_prompt_addition,
            &skill.first_message,
            window,
            cx,
        );
        self.editing_skill = None;
        self.status = Some(format!(
            "已填入内置技能「{}」模板，点击「添加新技能」加入列表",
            skill.name
        ));
        self.status_is_error = false;
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn set_skill_form_values(
        &mut self,
        name: &str,
        description: &str,
        id: &str,
        replaces: &str,
        prompt_addition: &str,
        first_message: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.skill_name
            .update(cx, |i, cx| i.set_value(name.to_string(), window, cx));
        self.skill_description
            .update(cx, |i, cx| i.set_value(description.to_string(), window, cx));
        self.skill_id
            .update(cx, |i, cx| i.set_value(id.to_string(), window, cx));
        self.skill_replaces
            .update(cx, |i, cx| i.set_value(replaces.to_string(), window, cx));
        self.skill_prompt_addition.update(cx, |i, cx| {
            i.set_value(prompt_addition.to_string(), window, cx)
        });
        self.skill_first_message.update(cx, |i, cx| {
            i.set_value(first_message.to_string(), window, cx)
        });
    }

    pub fn remove_skill(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        if index >= self.custom_skills.len() {
            return false;
        }
        self.custom_skills.remove(index);
        self.editing_skill = match self.editing_skill {
            Some(e) if e == index => None,
            Some(e) if e > index => Some(e - 1),
            other => other,
        };
        self.form_dirty = true;
        self.status = Some("已移除技能（点击「保存 AI 设置」后生效）".to_string());
        self.status_is_error = false;
        cx.notify();
        true
    }

    pub fn save_now(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let settings = CopilotSettings {
            background: self.background.read(cx).value().to_string(),
            settings: self.settings.read(cx).value().to_string(),
            notes: self.notes.read(cx).value().to_string(),
            requirements: self.requirements.read(cx).value().to_string(),
            writing_style: self.writing_style.read(cx).value().to_string(),
            custom_system_prompt: self.custom_system_prompt.read(cx).value().to_string(),
            use_custom_prompt: self.use_custom_prompt,
            custom_skills: self.custom_skills.clone(),
        };
        let result = self.core.update(cx, |core, cx| {
            let result = core.save_ai_settings(settings);
            cx.notify();
            result
        });
        match result {
            Ok(()) => {
                self.form_dirty = false;
                self.confirm_reset = false;
                self.status = Some(SAVE_MESSAGE.to_string());
                self.status_is_error = false;
                cx.emit(AiSettingsEvent::Saved(SAVE_MESSAGE.to_string()));
                cx.notify();
                Ok(())
            }
            Err(err) => {
                let msg = format!("保存失败（请先打开笔记本）: {err}");
                self.status = Some(msg.clone());
                self.status_is_error = true;
                cx.notify();
                Err(msg)
            }
        }
    }

    pub fn reset_to_defaults(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let result = self.core.update(cx, |core, cx| {
            let result = core.reset_copilot_settings().and_then(|defaults| {
                core.save_ai_settings(defaults.clone())?;
                Ok(defaults)
            });
            cx.notify();
            result
        });
        match result {
            Ok(defaults) => {
                self.apply_settings(defaults, window, cx);
                self.form_dirty = false;
                self.confirm_reset = false;
                self.editing_skill = None;
                let msg = "已恢复默认 AI 设置并同步到 .ai 章节";
                self.status = Some(msg.to_string());
                self.status_is_error = false;
                cx.emit(AiSettingsEvent::Saved(msg.to_string()));
                cx.notify();
                Ok(())
            }
            Err(err) => {
                let msg = format!("恢复默认设置失败: {err}");
                self.status = Some(msg.clone());
                self.status_is_error = true;
                cx.notify();
                Err(msg)
            }
        }
    }
}

struct SkillFormValues {
    name: String,
    description: String,
    id: String,
    replaces: String,
    prompt_addition: String,
    first_message: String,
}

impl SkillFormValues {
    fn into_skill(self, id: String) -> CustomSkill {
        CustomSkill {
            id,
            name: self.name,
            description: self.description,
            system_prompt_addition: self.prompt_addition,
            first_message: self.first_message,
            replaces_builtin: if self.replaces.is_empty() {
                None
            } else {
                Some(self.replaces)
            },
        }
    }
}

impl EventEmitter<AiSettingsEvent> for AiSettingsPanel {}

impl Render for AiSettingsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = crate::theme::colors(cx);

        let field = |label: &str, hint: &str, state: &Entity<TextareaState>| {
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap_2()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(13.))
                                .child(label.to_string()),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(colors.muted_foreground)
                                .child(hint.to_string()),
                        ),
                )
                .child(Textarea::new(state).w_full())
        };

        let small_input = |label: &str, state: &Entity<InputState>| {
            div()
                .flex_1()
                .min_w(px(200.))
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(colors.muted_foreground)
                        .child(label.to_string()),
                )
                .child(Input::new(state).w_full())
        };

        let mut body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_4()
            .p_3()
            .child(field(
                "故事背景 (Story Background)",
                "故事发生的世界背景、时代与上下文",
                &self.background,
            ))
            .child(field(
                "世界设定 (World Settings)",
                "世界规则、魔法体系、科技水平、势力格局等",
                &self.settings,
            ))
            .child(field(
                "重要笔记 (Important Notes)",
                "AI 需要记住或避免的关键事项",
                &self.notes,
            ))
            .child(field(
                "写作要求 (Requirements)",
                "输出篇幅、格式、视角与风格约束等具体要求",
                &self.requirements,
            ))
            .child(field(
                "文风 (Writing Style)",
                "偏好的写作风格、语气、叙事声音与修辞手法",
                &self.writing_style,
            ));

        let custom_prompt_section = div().w_full().flex().flex_col().gap_2().child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(13.))
                        .child("系统提示词 (System Prompt)"),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(colors.muted_foreground)
                        .child(format!(
                            "使用自定义系统提示词: {}",
                            if self.use_custom_prompt { "是" } else { "否" }
                        )),
                )
                .child({
                    let btn = Button::new("ai-toggle-custom-prompt-on")
                        .label("开")
                        .xsmall()
                        .toggled(self.use_custom_prompt);
                    let btn = if self.use_custom_prompt {
                        btn.primary()
                    } else {
                        btn.ghost()
                    };
                    btn.on_click(cx.listener(|this, _, window, cx| {
                        this.set_use_custom_prompt(true, window, cx);
                    }))
                })
                .child({
                    let btn = Button::new("ai-toggle-custom-prompt-off")
                        .label("关")
                        .xsmall()
                        .toggled(!self.use_custom_prompt);
                    let btn = if !self.use_custom_prompt {
                        btn.primary()
                    } else {
                        btn.ghost()
                    };
                    btn.on_click(cx.listener(|this, _, window, cx| {
                        this.set_use_custom_prompt(false, window, cx);
                    }))
                }),
        );

        let custom_prompt_section = if self.use_custom_prompt {
            custom_prompt_section.child(Textarea::new(&self.custom_system_prompt).w_full())
        } else {
            custom_prompt_section.child(
                div()
                    .w_full()
                    .p_2()
                    .rounded_sm()
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.secondary)
                    .text_size(px(11.))
                    .text_color(colors.muted_foreground)
                    .child(format!(
                        "默认系统提示词预览：\n{}",
                        get_default_system_prompt()
                    )),
            )
        };
        body = body.child(custom_prompt_section);

        let mut skills_section = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .pt_2()
            .border_t_1()
            .border_color(colors.border)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(13.))
                    .child("自定义技能 (Custom Skills)"),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(colors.muted_foreground)
                    .child(
                        "技能是针对特定写作任务的专项模式，Agent 可通过 activate_skill 工具激活。可新增技能或覆盖内置技能。",
                    ),
            );

        let mut builtin_row = div().flex().flex_wrap().items_center().gap_1().child(
            div()
                .text_size(px(11.))
                .text_color(colors.muted_foreground)
                .child("内置技能模板："),
        );
        for (id, name) in &self.builtin_skill_options {
            let builtin_id = id.clone();
            builtin_row = builtin_row.child(
                Button::new(format!("ai-builtin-skill-{id}"))
                    .label(format!("{name} ({id})"))
                    .xsmall()
                    .ghost()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.fill_builtin_override(&builtin_id, window, cx);
                    })),
            );
        }
        skills_section = skills_section.child(builtin_row);

        if self.custom_skills.is_empty() {
            skills_section = skills_section.child(
                div()
                    .text_size(px(12.))
                    .text_color(colors.muted_foreground)
                    .child("暂无自定义技能"),
            );
        } else {
            for (index, skill) in self.custom_skills.iter().enumerate() {
                let mut item = div()
                    .w_full()
                    .p_2()
                    .rounded_md()
                    .border_1()
                    .border_color(colors.border)
                    .bg(colors.popover)
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_size(px(12.))
                                            .child(skill.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(colors.muted_foreground)
                                            .child(format!("({})", skill.id)),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_1()
                                    .child(
                                        Button::new(format!("ai-skill-edit-{index}"))
                                            .label("编辑")
                                            .xsmall()
                                            .secondary()
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.load_skill_into_form(index, window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("ai-skill-remove-{index}"))
                                            .label("删除")
                                            .xsmall()
                                            .ghost()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.remove_skill(index, cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(colors.muted_foreground)
                            .child(skill.description.clone()),
                    );
                if let Some(replaces) = &skill.replaces_builtin {
                    item = item.child(
                        div()
                            .text_size(px(11.))
                            .text_color(colors.accent)
                            .child(format!("替换内置技能: {replaces}")),
                    );
                }
                if self.editing_skill == Some(index) {
                    item = item.border_color(colors.primary);
                }
                skills_section = skills_section.child(item);
            }
        }

        let skill_form = div()
            .w_full()
            .mt_1()
            .p_2()
            .rounded_md()
            .bg(colors.secondary)
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if self.editing_skill.is_some() {
                        "编辑选中技能"
                    } else {
                        "添加新技能"
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(small_input("名称", &self.skill_name))
                    .child(small_input("描述", &self.skill_description)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(small_input("ID（留空自动生成）", &self.skill_id))
                    .child(small_input(
                        "替换的内置技能ID（可选）",
                        &self.skill_replaces,
                    )),
            )
            .child(field(
                "系统提示追加 (system_prompt_addition)",
                "激活该技能时追加的指令",
                &self.skill_prompt_addition,
            ))
            .child(field(
                "开场第一条消息 (first_message)",
                "技能激活后 AI 的第一句开场白",
                &self.skill_first_message,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("ai-skill-add")
                            .label("添加新技能")
                            .small()
                            .primary()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_skill_from_form(window, cx);
                            })),
                    )
                    .child(
                        Button::new("ai-skill-update")
                            .label("更新选中技能")
                            .small()
                            .secondary()
                            .disabled(self.editing_skill.is_none())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.update_selected_skill(window, cx);
                            })),
                    ),
            );
        skills_section = skills_section.child(skill_form);
        body = body.child(skills_section);

        let root = div()
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .bg(colors.background)
            .text_color(colors.foreground)
            .font_family(SharedString::from(crate::theme::FONT_FAMILY))
            .text_size(px(12.))
            .child(
                div()
                    .w_full()
                    .px_3()
                    .py_2()
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(colors.border)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(13.))
                                    .child("AI 写作设置"),
                            )
                            .child(if self.form_dirty {
                                div()
                                    .text_size(px(11.))
                                    .text_color(colors.warning)
                                    .child("未保存更改")
                            } else {
                                div()
                                    .text_size(px(11.))
                                    .text_color(colors.muted_foreground)
                                    .child("已同步")
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("ai-settings-reload")
                                    .label("重新载入")
                                    .small()
                                    .secondary()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.reload_from_core(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("ai-settings-close")
                                    .label("关闭")
                                    .small()
                                    .ghost()
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(AiSettingsEvent::Close);
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .id("ai-settings-scroll")
                    .w_full()
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(body),
            );

        let mut bottom_left = div().flex().items_center().gap_2().child(
            Button::new("ai-settings-save")
                .label("保存 AI 设置")
                .small()
                .primary()
                .on_click(cx.listener(|this, _, _, cx| {
                    let _ = this.save_now(cx);
                })),
        );

        if self.confirm_reset {
            bottom_left = bottom_left
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(colors.warning)
                        .child("确认清空当前 AI 设置并恢复默认？"),
                )
                .child(
                    Button::new("ai-settings-confirm-reset")
                        .label("确认恢复默认")
                        .small()
                        .danger()
                        .on_click(cx.listener(|this, _, window, cx| {
                            let _ = this.reset_to_defaults(window, cx);
                        })),
                )
                .child(
                    Button::new("ai-settings-cancel-reset")
                        .label("取消")
                        .small()
                        .ghost()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm_reset = false;
                            cx.notify();
                        })),
                );
        } else {
            bottom_left = bottom_left.child(
                Button::new("ai-settings-reset")
                    .label("恢复默认设置")
                    .small()
                    .secondary()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.confirm_reset = true;
                        cx.notify();
                    })),
            );
        }

        let mut bottom_bar = div()
            .w_full()
            .px_3()
            .py_2()
            .flex()
            .flex_col()
            .gap_1()
            .border_t_1()
            .border_color(colors.border)
            .child(bottom_left);

        if let Some(status) = &self.status {
            bottom_bar = bottom_bar.child(
                div()
                    .text_size(px(11.5))
                    .text_color(if self.status_is_error {
                        colors.danger
                    } else {
                        colors.success
                    })
                    .child(status.clone()),
            );
        }

        root.child(bottom_bar)
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::{TestAppContext, VisualTestContext};
    use safe_writing_core::{
        config::Config,
        copilot::{AI_PASSAGE_NAME, CopilotSettings},
    };

    use super::*;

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
        core
    }

    #[gpui::test]
    fn save_syncs_ai_passage_and_custom_skill_roundtrip(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::apply_theme("dark", cx);
        });
        let tmp = tempfile::tempdir().unwrap();
        let core = make_core(tmp.path());
        let core_entity = cx.new(|_| core);
        let core_for_view = core_entity.clone();
        let (panel, vcx) =
            cx.add_window_view(move |window, cx| AiSettingsPanel::new(core_for_view, window, cx));
        draw_panel(vcx);

        let events = Rc::new(RefCell::new(Vec::new()));
        let events_for_sub = events.clone();
        vcx.update(|_, cx| {
            cx.subscribe(&panel, move |_panel, ev: &AiSettingsEvent, _cx| {
                events_for_sub.borrow_mut().push(ev.clone());
            })
            .detach();
        });

        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.background.update(cx, |i, cx| {
                    i.set_value("星海大陆与双月纪元", window, cx);
                });
                p.settings.update(cx, |i, cx| {
                    i.set_value("魔力来自潮汐", window, cx);
                });
                p.requirements.update(cx, |i, cx| {
                    i.set_value("每章两千字", window, cx);
                });
                p.writing_style.update(cx, |i, cx| {
                    i.set_value("冷峻诗意", window, cx);
                });
                p.set_use_custom_prompt(true, window, cx);
                p.custom_system_prompt.update(cx, |i, cx| {
                    i.set_value("你是特别定制的写作伙伴", window, cx);
                });
                p.skill_name.update(cx, |i, cx| {
                    i.set_value("潮汐设定助手", window, cx);
                });
                p.skill_description.update(cx, |i, cx| {
                    i.set_value("帮助完善潮汐魔法规则", window, cx);
                });
                p.skill_replaces.update(cx, |i, cx| {
                    i.set_value("define_background", window, cx);
                });
                p.skill_prompt_addition.update(cx, |i, cx| {
                    i.set_value("Always ask about moon tides & phases", window, cx);
                });
                p.skill_first_message.update(cx, |i, cx| {
                    i.set_value("我们来聊聊月潮规则吧！", window, cx);
                });
                assert!(p.add_skill_from_form(window, cx));
                assert!(p.form_dirty);
                assert_eq!(p.custom_skills.len(), 1);
                assert!(!p.custom_skills[0].id.is_empty());
                assert_eq!(
                    p.custom_skills[0].replaces_builtin.as_deref(),
                    Some("define_background")
                );
                assert_eq!(p.save_now(cx), Ok(()));
                assert!(!p.form_dirty);
            });
        });

        assert!(events.borrow().iter().any(|e| matches!(
            e,
            AiSettingsEvent::Saved(msg) if msg.contains("AI 设置已保存")
        )));

        let loaded = vcx
            .update(|_, cx| core_entity.read_with(cx, |core, _| core.load_ai_settings().unwrap()));
        assert_eq!(loaded.background, "星海大陆与双月纪元");
        assert_eq!(loaded.settings, "魔力来自潮汐");
        assert!(loaded.use_custom_prompt);
        assert_eq!(loaded.custom_system_prompt, "你是特别定制的写作伙伴");
        assert_eq!(loaded.custom_skills.len(), 1);
        assert_eq!(loaded.custom_skills[0].name, "潮汐设定助手");

        let ai_content = vcx.update(|_, cx| {
            core_entity.read_with(cx, |core, _| {
                core.get_passages()
                    .unwrap()
                    .into_iter()
                    .find(|p| p.title == AI_PASSAGE_NAME)
                    .map(|p| p.content)
            })
        });
        let xml = ai_content.expect("save_ai_settings must create .ai passage");
        assert!(xml.contains("<custom_skills>"));
        assert!(xml.contains("星海大陆与双月纪元"));
        let roundtrip = CopilotSettings::from_xml(&xml).unwrap();
        assert_eq!(roundtrip, loaded);

        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                assert!(p.load_skill_into_form(0, window, cx));
                p.skill_description.update(cx, |i, cx| {
                    i.set_value("更新后的技能描述", window, cx);
                });
                assert!(p.update_selected_skill(window, cx));
                assert_eq!(p.custom_skills[0].description, "更新后的技能描述");
                assert!(p.save_now(cx).is_ok());
                p.reload_from_core(window, cx);
                assert!(!p.form_dirty);
                assert_eq!(
                    p.background.read(cx).value().to_string(),
                    "星海大陆与双月纪元"
                );
            });
        });

        draw_panel(vcx);
    }

    #[gpui::test]
    fn external_notify_keeps_edits_and_reset_restores_defaults(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::apply_theme("dark", cx);
        });
        let tmp = tempfile::tempdir().unwrap();
        let mut core = make_core(tmp.path());
        let seeded = CopilotSettings {
            background: "已保存的旧背景".to_string(),
            ..Default::default()
        };
        core.save_ai_settings(seeded).unwrap();

        let core_entity = cx.new(|_| core);
        let core_for_view = core_entity.clone();
        let (panel, vcx) =
            cx.add_window_view(move |window, cx| AiSettingsPanel::new(core_for_view, window, cx));
        draw_panel(vcx);

        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                assert_eq!(p.background.read(cx).value().to_string(), "已保存的旧背景");
                p.background.update(cx, |i, cx| {
                    i.set_value("尚未保存的本地草稿", window, cx);
                });
                p.set_use_custom_prompt(true, window, cx);
                assert!(p.form_dirty);
            });
        });

        vcx.update(|_, cx| {
            core_entity.update(cx, |core, cx| {
                let _ = core.add_passage("外部新章节");
                cx.notify();
            });
        });

        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                assert_eq!(
                    p.background.read(cx).value().to_string(),
                    "尚未保存的本地草稿"
                );
                assert!(p.form_dirty);
                assert!(p.reset_to_defaults(window, cx).is_ok());
                assert!(!p.form_dirty);
                assert!(!p.use_custom_prompt);
                assert!(p.custom_skills.is_empty());
                assert_eq!(p.background.read(cx).value().to_string(), "");
            });
        });

        let reloaded = vcx
            .update(|_, cx| core_entity.read_with(cx, |core, _| core.load_ai_settings().unwrap()));
        assert_eq!(reloaded, CopilotSettings::default());
        draw_panel(vcx);
    }
}
