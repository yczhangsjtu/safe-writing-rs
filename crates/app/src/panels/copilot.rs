use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, Global, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use gpui_kit::{
    base::{TextView, Textarea},
    component::{
        Disableable as _, Sizable as _,
        button::{Button, ButtonVariants as _},
    },
};
use safe_writing_core::{
    AppCore,
    agent::session::{ToolCall, ToolCallStatus},
    llm::{StreamOutcome, StreamStatus},
};
use serde_json::Value;
use tokio::sync::mpsc;

use gpui_kit::base::input::{InputEvent, TextareaState};

struct BaseLayerInitialized;
impl Global for BaseLayerInitialized {}

fn ensure_base_layer_init(cx: &mut App) {
    if !cx.has_global::<BaseLayerInitialized>() {
        gpui_kit::base::init(cx);
        cx.set_global(BaseLayerInitialized);
    }
}

enum StreamMsg {
    Delta(String),
    Done(Result<StreamOutcome, String>),
}

pub struct CopilotPanel {
    core: Entity<AppCore>,
    input: Entity<TextareaState>,
    scroll: ScrollHandle,
    streaming: bool,
    streaming_text: String,
    abort: Arc<AtomicBool>,
    abort_requested: bool,
    auto_continue: bool,
    tool_rounds: usize,
    show_skills: bool,
    error: Option<String>,
    stream_id: u64,
    _subscriptions: Vec<Subscription>,
}

impl CopilotPanel {
    pub fn new(core: Entity<AppCore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        ensure_base_layer_init(cx);
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("给 AI 下指令，Enter 发送，Shift+Enter 换行…")
                .rows(2)
                .auto_grow(2, 6)
                .submit_on_enter(true)
        });
        let enter_sub = cx.subscribe_in(
            &input,
            window,
            |this, input, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { shift: false, .. } = event {
                    let prompt = input.read(cx).value().to_string();
                    if this.submit_prompt(prompt, cx) {
                        input.update(cx, |inp, cx| inp.set_value("", window, cx));
                    }
                }
            },
        );

        Self {
            core,
            input,
            scroll: ScrollHandle::new(),
            streaming: false,
            streaming_text: String::new(),
            abort: Arc::new(AtomicBool::new(false)),
            abort_requested: false,
            auto_continue: true,
            tool_rounds: 0,
            show_skills: false,
            error: None,
            stream_id: 0,
            _subscriptions: vec![enter_sub],
        }
    }

    pub fn is_streaming(&self) -> bool {
        self.streaming
    }

    pub fn abort(&mut self, cx: &mut Context<Self>) {
        if !self.streaming {
            return;
        }
        self.abort.store(true, Ordering::SeqCst);
        self.abort_requested = true;
        cx.notify();
    }

    fn current_passage(core: &AppCore) -> String {
        core.get_current_passage_index()
            .ok()
            .and_then(|idx| {
                core.get_passages()
                    .ok()
                    .and_then(|passages| passages.get(idx).map(|p| p.content.clone()))
            })
            .unwrap_or_default()
    }

    fn submit_prompt(&mut self, prompt: String, cx: &mut Context<Self>) -> bool {
        if prompt.trim().is_empty() {
            return false;
        }
        if self.streaming {
            self.error = Some("正在生成，请先停止".to_string());
            cx.notify();
            return false;
        }

        let prepared = self.core.update(cx, |core, cx| {
            let result = core.get_current_file().and_then(|_| {
                let passage = Self::current_passage(core);
                core.prepare_agent_message(prompt.trim(), &passage)
            });
            cx.notify();
            result
        });

        match prepared {
            Ok(messages) => {
                self.tool_rounds = 0;
                self.error = None;
                self.start_stream(messages, cx);
                true
            }
            Err(err) => {
                self.error = Some(err.to_string());
                cx.notify();
                false
            }
        }
    }

    fn start_skill(&mut self, skill_id: String, cx: &mut Context<Self>) {
        if self.streaming {
            self.error = Some("正在生成，请先停止".to_string());
            cx.notify();
            return;
        }
        let result = self.core.update(cx, |core, cx| {
            let result = core.get_current_file().and_then(|_| {
                let passage = Self::current_passage(core);
                core.start_skill_turn(&skill_id, &passage)
            });
            cx.notify();
            result
        });
        match result {
            Ok((_kickoff, messages)) => {
                self.tool_rounds = 0;
                self.error = None;
                self.show_skills = false;
                self.start_stream(messages, cx);
            }
            Err(err) => {
                self.error = Some(err.to_string());
                cx.notify();
            }
        }
    }

    fn start_stream(&mut self, messages: Vec<Value>, cx: &mut Context<Self>) {
        let url = self.core.read(cx).get_config().llamacpp_url;
        let abort = Arc::new(AtomicBool::new(false));
        let task_abort = abort.clone();
        self.abort = abort;
        self.abort_requested = false;
        self.streaming = true;
        self.streaming_text.clear();
        self.stream_id += 1;
        let stream_id = self.stream_id;
        self.scroll.scroll_to_bottom();
        cx.notify();

        let (tx, mut rx) = mpsc::unbounded_channel::<StreamMsg>();
        crate::runtime::tokio_runtime().handle().spawn(async move {
            let client = Default::default();
            let result = {
                let mut on_delta = |chunk: &str| {
                    let _ = tx.send(StreamMsg::Delta(chunk.to_string()));
                };
                safe_writing_core::llm::stream_chat_completion(
                    &client,
                    &url,
                    &messages,
                    task_abort,
                    &mut on_delta,
                )
                .await
            };
            let _ = tx.send(StreamMsg::Done(result.map_err(|e| e.to_string())));
        });

        cx.spawn(async move |this, cx| {
            let mut finished = false;
            loop {
                while let Ok(msg) = rx.try_recv() {
                    match msg {
                        StreamMsg::Delta(delta) => {
                            let alive = this.update(cx, |this, cx| {
                                if this.stream_id != stream_id || !this.streaming {
                                    return false;
                                }
                                this.streaming_text.push_str(&delta);
                                this.scroll.scroll_to_bottom();
                                cx.notify();
                                true
                            });
                            if !matches!(alive, Ok(true)) {
                                return;
                            }
                        }
                        StreamMsg::Done(result) => {
                            finished = true;
                            let alive = this.update(cx, |this, cx| {
                                if this.stream_id != stream_id {
                                    return false;
                                }
                                this.finish_stream(result, cx);
                                true
                            });
                            if !matches!(alive, Ok(true)) {
                                return;
                            }
                            break;
                        }
                    }
                }

                if finished {
                    break;
                }
                if rx.is_closed() {
                    let _ = this.update(cx, |this, cx| {
                        if this.stream_id == stream_id && this.streaming {
                            this.streaming = false;
                            this.abort_requested = false;
                            this.streaming_text.clear();
                            this.error = Some("LLM 流式任务提前结束".to_string());
                            cx.notify();
                        }
                    });
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
            }
        })
        .detach();
    }

    fn finish_stream(&mut self, result: Result<StreamOutcome, String>, cx: &mut Context<Self>) {
        self.streaming = false;
        self.abort_requested = false;
        self.streaming_text.clear();

        match result {
            Ok(outcome) => {
                if !outcome.content.is_empty() || outcome.status == StreamStatus::Done {
                    let finished = self.core.update(cx, |core, cx| {
                        let r = core.finish_agent_response(&outcome.content);
                        cx.notify();
                        r
                    });
                    match finished {
                        Ok(message) => {
                            if outcome.status == StreamStatus::Done {
                                let mut auto_ids = Vec::new();
                                if let Some(tool_calls) = &message.tool_calls {
                                    for tc in tool_calls {
                                        if tc.status == ToolCallStatus::Confirmed {
                                            auto_ids.push(tc.id.clone());
                                        }
                                    }
                                }

                                let mut executed_any = false;
                                for id in auto_ids {
                                    let exec = self.core.update(cx, |core, cx| {
                                        let r = core.execute_confirmed_tool(&id);
                                        cx.notify();
                                        r
                                    });
                                    match exec {
                                        Ok(_) => executed_any = true,
                                        Err(err) => {
                                            self.error = Some(format!("自动执行工具失败: {err}"));
                                        }
                                    }
                                }

                                let has_pending = !self
                                    .core
                                    .read(cx)
                                    .get_pending_tool_calls()
                                    .unwrap_or_default()
                                    .is_empty();
                                if executed_any
                                    && !has_pending
                                    && self.auto_continue
                                    && self.tool_rounds < 6
                                {
                                    self.tool_rounds += 1;
                                    self.start_continuation(cx);
                                    return;
                                }
                            }
                        }
                        Err(err) => {
                            self.error = Some(err.to_string());
                        }
                    }
                }
            }
            Err(err) => {
                self.error = Some(err);
            }
        }

        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    fn start_continuation(&mut self, cx: &mut Context<Self>) {
        if self.streaming {
            return;
        }
        let built = self.core.update(cx, |core, cx| {
            let passage = Self::current_passage(core);
            let r = core.build_agent_continuation(&passage);
            cx.notify();
            r
        });
        match built {
            Ok(messages) => self.start_stream(messages, cx),
            Err(err) => {
                self.error = Some(err.to_string());
                cx.notify();
            }
        }
    }

    fn confirm_pending_tool(&mut self, tool_id: &str, cx: &mut Context<Self>) {
        if self.streaming {
            return;
        }
        let result = self.core.update(cx, |core, cx| {
            let r = core
                .confirm_tool_call(tool_id, true)
                .and_then(|_| core.execute_confirmed_tool(tool_id).map(|_| ()));
            cx.notify();
            r
        });
        if let Err(ref err) = result {
            self.error = Some(err.to_string());
        }
        self.continue_after_tool_decision(result.is_ok(), cx);
    }

    fn reject_pending_tool(&mut self, tool_id: &str, cx: &mut Context<Self>) {
        if self.streaming {
            return;
        }
        let result = self.core.update(cx, |core, cx| {
            let r = core.reject_tool_call(tool_id);
            cx.notify();
            r
        });
        if let Err(ref err) = result {
            self.error = Some(err.to_string());
        }
        self.continue_after_tool_decision(result.is_ok(), cx);
    }

    fn confirm_all_pending(&mut self, cx: &mut Context<Self>) {
        if self.streaming {
            return;
        }
        let ids: Vec<String> = self
            .core
            .read(cx)
            .get_pending_tool_calls()
            .unwrap_or_default()
            .into_iter()
            .map(|tc| tc.id)
            .collect();
        let mut all_ok = true;
        self.core.update(cx, |core, cx| {
            for id in &ids {
                if let Err(err) = core
                    .confirm_tool_call(id, true)
                    .and_then(|_| core.execute_confirmed_tool(id).map(|_| ()))
                {
                    all_ok = false;
                    self.error = Some(err.to_string());
                }
            }
            cx.notify();
        });
        self.continue_after_tool_decision(all_ok, cx);
    }

    fn continue_after_tool_decision(&mut self, ok: bool, cx: &mut Context<Self>) {
        let pending_empty = self
            .core
            .read(cx)
            .get_pending_tool_calls()
            .map(|p| p.is_empty())
            .unwrap_or(false);
        if ok && pending_empty && self.auto_continue && !self.streaming {
            self.start_continuation(cx);
        } else {
            cx.notify();
        }
    }

    fn execute_confirmed_tool(&mut self, tool_id: &str, cx: &mut Context<Self>) {
        if self.streaming {
            return;
        }
        let result = self.core.update(cx, |core, cx| {
            let r = core.execute_confirmed_tool(tool_id);
            cx.notify();
            r
        });
        if let Err(err) = result {
            self.error = Some(err.to_string());
        }
        cx.notify();
    }

    fn render_message(
        msg: &safe_writing_core::agent::session::SessionMessage,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = crate::theme::colors(cx);
        let (role_label, card_bg, border_color, label_color) = match msg.role.as_str() {
            "user" => (
                "你".to_string(),
                colors.secondary,
                colors.accent,
                colors.foreground,
            ),
            "assistant" => (
                "Agent".to_string(),
                colors.group_box,
                colors.border,
                colors.primary,
            ),
            "tool" => (
                "工具结果".to_string(),
                colors.background,
                colors.border,
                colors.muted_foreground,
            ),
            other => (
                other.to_string(),
                colors.muted,
                colors.border,
                colors.muted_foreground,
            ),
        };

        let mut body = div().flex().flex_col().gap_1();
        if msg.role == "assistant" && !msg.content.is_empty() {
            body = body.child(
                TextView::markdown(format!("cp-md-{}", msg.id), msg.content.clone())
                    .selectable(true)
                    .text_size(px(12.5)),
            );
        } else if msg.role == "tool" {
            let mut preview: String = msg.content.chars().take(600).collect();
            if msg.content.chars().count() > 600 {
                preview.push('…');
            }
            body = body.child(
                div()
                    .text_size(px(12.))
                    .text_color(colors.muted_foreground)
                    .child(preview),
            );
        } else if !msg.content.is_empty() {
            body = body.child(div().text_size(px(12.5)).child(msg.content.clone()));
        }

        if let Some(tool_calls) = &msg.tool_calls {
            for tc in tool_calls {
                let (badge, badge_color) = match tc.status {
                    ToolCallStatus::Pending => ("Pending", colors.warning),
                    ToolCallStatus::Confirmed => ("Confirmed", colors.info),
                    ToolCallStatus::Executed => ("Executed", colors.success),
                    ToolCallStatus::Failed => ("Failed", colors.danger),
                    ToolCallStatus::Cancelled => ("Cancelled", colors.muted_foreground),
                };
                let mut line = div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.))
                    .child(
                        div()
                            .text_color(colors.muted_foreground)
                            .child(format!("🔧 {} · ", tc.tool_name)),
                    )
                    .child(div().text_color(badge_color).child(badge));

                if tc.status == ToolCallStatus::Confirmed {
                    let id = tc.id.clone();
                    line = line.child(
                        Button::new(format!("cp-exec-tool-{}", tc.id))
                            .small()
                            .label("执行")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.execute_confirmed_tool(&id, cx);
                            })),
                    );
                }
                body = body.child(line);
            }
        }

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(border_color)
            .bg(card_bg)
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(label_color)
                    .child(role_label),
            )
            .child(body)
            .into_any_element()
    }

    fn render_pending_card(&self, tc: &ToolCall, cx: &mut Context<Self>) -> AnyElement {
        let colors = crate::theme::colors(cx);
        let pretty_args = serde_json::to_string_pretty(&tc.arguments)
            .unwrap_or_else(|_| tc.arguments.to_string());
        let id_confirm = tc.id.clone();
        let id_reject = tc.id.clone();

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(colors.warning)
            .bg(colors.group_box)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(colors.foreground)
                            .child(format!("🔧 {}", tc.tool_name)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_2()
                            .child(
                                Button::new(format!("cp-confirm-{}", tc.id))
                                    .small()
                                    .primary()
                                    .disabled(self.streaming)
                                    .label("确认执行")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.confirm_pending_tool(&id_confirm, cx);
                                    })),
                            )
                            .child(
                                Button::new(format!("cp-reject-{}", tc.id))
                                    .small()
                                    .danger()
                                    .disabled(self.streaming)
                                    .label("拒绝")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.reject_pending_tool(&id_reject, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(colors.muted_foreground)
                    .child(pretty_args),
            )
            .into_any_element()
    }
}

impl Render for CopilotPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = crate::theme::colors(cx);
        let (has_file, messages, has_compressed, skills, pending, has_tool_results) = {
            let core = self.core.read(cx);
            let session = core.get_session().ok();
            let messages = session
                .as_ref()
                .map(|s| {
                    s.messages
                        .iter()
                        .filter(|m| !m.compressed)
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let has_compressed = session
                .as_ref()
                .map(|s| s.messages.iter().any(|m| m.compressed))
                .unwrap_or(false);
            let has_tool_results = session
                .as_ref()
                .map(|s| s.messages.iter().any(|m| m.role == "tool" && !m.compressed))
                .unwrap_or(false);
            (
                core.get_current_file().is_ok(),
                messages,
                has_compressed,
                core.get_skills(),
                core.get_pending_tool_calls().unwrap_or_default(),
                has_tool_results,
            )
        };

        let (pill_text, pill_color) = if self.streaming {
            ("生成中…", colors.info)
        } else if self.error.is_some() {
            ("错误", colors.danger)
        } else {
            ("就绪", colors.success)
        };

        let mut header_buttons = div().flex().flex_row().gap_1().flex_wrap().child(
            Button::new("cp-toggle-skills")
                .small()
                .label("技能")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.show_skills = !this.show_skills;
                    cx.notify();
                })),
        );
        header_buttons = header_buttons.child(
            Button::new("cp-toggle-auto-continue")
                .small()
                .label(format!(
                    "自动继续: {}",
                    if self.auto_continue { "开" } else { "关" }
                ))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.auto_continue = !this.auto_continue;
                    cx.notify();
                })),
        );

        let mut root = div()
            .id("copilot-panel")
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .bg(colors.background)
            .text_color(colors.foreground)
            .font_family(crate::theme::FONT_FAMILY)
            .text_size(px(12.5))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .border_b_1()
                    .border_color(colors.border)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(div().text_size(px(13.)).child("AI 助手 (Agent)"))
                            .child(
                                div()
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(colors.muted)
                                    .text_size(px(12.))
                                    .text_color(pill_color)
                                    .child(pill_text),
                            ),
                    )
                    .child(header_buttons),
            );

        if self.show_skills {
            let mut skill_list = div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1()
                .px_3()
                .py_2()
                .border_b_1()
                .border_color(colors.border)
                .bg(colors.muted);
            for skill in skills {
                let skill_id = skill.id.clone();
                skill_list = skill_list.child(
                    div()
                        .id(SharedString::from(format!("cp-skill-{}", skill.id)))
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_2()
                        .rounded_md()
                        .bg(colors.group_box)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.start_skill(skill_id.clone(), cx);
                        }))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(colors.foreground)
                                .child(skill.name),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(colors.muted_foreground)
                                .child(skill.description),
                        ),
                );
            }
            root = root.child(skill_list);
        }

        if !has_file {
            root = root.child(
                div()
                    .mx_3()
                    .mt_2()
                    .px_2()
                    .py_2()
                    .rounded_md()
                    .bg(colors.muted)
                    .text_size(px(12.))
                    .text_color(colors.muted_foreground)
                    .child("请先在左侧解锁或选择一个笔记本"),
            );
        }

        let mut message_list = div().w_full().flex().flex_col().gap_2().p_3();
        if has_compressed {
            message_list = message_list.child(
                div()
                    .w_full()
                    .py_1()
                    .text_center()
                    .text_size(px(12.))
                    .text_color(colors.muted_foreground)
                    .child("历史已压缩"),
            );
        }
        if has_file && messages.is_empty() && !self.streaming {
            message_list = message_list.child(
                div()
                    .text_size(px(12.))
                    .text_color(colors.muted_foreground)
                    .child("向 Agent 描述写作需求，它会按需调用工具读写章节和工作区。"),
            );
        }
        for msg in &messages {
            message_list = message_list.child(Self::render_message(msg, cx));
        }
        if self.streaming {
            let mut bubble = div()
                .w_full()
                .flex()
                .flex_col()
                .gap_2()
                .p_2()
                .rounded_md()
                .border_1()
                .border_color(colors.accent)
                .bg(colors.group_box)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(colors.primary)
                                .child("Agent"),
                        )
                        .child(
                            Button::new("cp-stop-inline")
                                .small()
                                .danger()
                                .disabled(self.abort_requested)
                                .label("停止生成")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.abort(cx);
                                })),
                        ),
                );
            if self.streaming_text.is_empty() {
                bubble = bubble.child(
                    div()
                        .text_size(px(12.))
                        .text_color(colors.muted_foreground)
                        .child(if self.abort_requested {
                            "正在停止…".to_string()
                        } else {
                            "思考中…▌".to_string()
                        }),
                );
            } else {
                bubble = bubble.child(
                    div()
                        .text_size(px(12.5))
                        .child(format!("{}▌", self.streaming_text)),
                );
            }
            message_list = message_list.child(bubble);
        }

        root = root.child(
            div()
                .id("copilot-messages-scroll")
                .w_full()
                .flex_1()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(message_list),
        );

        if !pending.is_empty() {
            let mut section = div()
                .w_full()
                .flex()
                .flex_col()
                .gap_2()
                .px_3()
                .pt_2()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(colors.warning)
                                .child(format!("待审批工具调用 ({})", pending.len())),
                        )
                        .children(if pending.len() > 1 {
                            Some(
                                Button::new("cp-confirm-all")
                                    .small()
                                    .primary()
                                    .disabled(self.streaming)
                                    .label("全部允许")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.confirm_all_pending(cx);
                                    })),
                            )
                        } else {
                            None
                        }),
                );
            for tc in &pending {
                section = section.child(self.render_pending_card(tc, cx));
            }
            root = root.child(section);
        }

        if let Some(err) = self.error.clone() {
            root = root.child(
                div()
                    .mx_3()
                    .mt_2()
                    .p_2()
                    .rounded_md()
                    .border_1()
                    .border_color(colors.danger)
                    .bg(colors.muted)
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(colors.danger)
                            .child(err),
                    )
                    .child(
                        Button::new("cp-dismiss-error")
                            .small()
                            .label("关闭")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.error = None;
                                cx.notify();
                            })),
                    ),
            );
        }

        let mut actions = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(
                Button::new("cp-send")
                    .small()
                    .primary()
                    .disabled(self.streaming || !has_file)
                    .label("发送")
                    .on_click(cx.listener(|this, _, window, cx| {
                        let prompt = this.input.read(cx).value().to_string();
                        if this.submit_prompt(prompt, cx) {
                            this.input
                                .update(cx, |inp, cx| inp.set_value("", window, cx));
                        }
                    })),
            )
            .child(
                Button::new("cp-stop")
                    .small()
                    .danger()
                    .disabled(!self.streaming)
                    .label("停止")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.abort(cx);
                    })),
            );
        if !self.streaming && pending.is_empty() && has_tool_results && has_file {
            actions = actions.child(
                Button::new("cp-continue-tools")
                    .small()
                    .label("发送工具结果并继续")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tool_rounds = 0;
                        this.start_continuation(cx);
                    })),
            );
        }

        root.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .border_t_1()
                .border_color(colors.border)
                .child(
                    div()
                        .w_full()
                        .rounded_md()
                        .border_1()
                        .border_color(colors.input)
                        .bg(colors.background)
                        .p_1()
                        .child(Textarea::new(&self.input)),
                )
                .child(actions),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};
    use std::{
        io::{ErrorKind, Read, Write},
        net::{TcpListener, TcpStream},
        path::PathBuf,
        sync::{
            Mutex,
            atomic::{AtomicUsize, Ordering},
        },
        thread,
        time::Instant,
    };

    fn delta_frame(content: &str, done: bool) -> Vec<u8> {
        let mut s = format!(
            "data: {}\n\n",
            serde_json::json!({"choices": [{"delta": {"content": content}}]})
        );
        if done {
            s.push_str("data: [DONE]\n\n");
        }
        s.into_bytes()
    }

    #[derive(Clone)]
    struct MockResponse {
        chunks: Vec<Vec<u8>>,
        delay: Duration,
        hold: Duration,
    }

    fn text_response(chunks: &[&str]) -> MockResponse {
        let last = chunks.len().saturating_sub(1);
        MockResponse {
            chunks: chunks
                .iter()
                .enumerate()
                .map(|(i, c)| delta_frame(c, i == last))
                .collect(),
            delay: Duration::from_millis(10),
            hold: Duration::ZERO,
        }
    }

    struct MockServer {
        url: String,
        stop: Arc<AtomicBool>,
        count: Arc<AtomicUsize>,
        bodies: Arc<Mutex<Vec<String>>>,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl MockServer {
        fn start(respond: impl Fn(usize) -> MockResponse + Send + Sync + 'static) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let addr = listener.local_addr().unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let count = Arc::new(AtomicUsize::new(0));
            let bodies = Arc::new(Mutex::new(Vec::new()));
            let server_stop = stop.clone();
            let server_count = count.clone();
            let server_bodies = bodies.clone();

            let handle = thread::spawn(move || {
                let respond = respond;
                let mut req_idx = 0usize;
                while !server_stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                            let idx = req_idx;
                            req_idx += 1;
                            server_count.fetch_add(1, Ordering::SeqCst);
                            let spec = respond(idx);
                            if let Some(body) = read_request(&mut stream) {
                                server_bodies.lock().unwrap().push(body);
                                write_response(&mut stream, &spec, &server_stop);
                            }
                        }
                        Err(e) if e.kind() == ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => {
                            thread::sleep(Duration::from_millis(10));
                        }
                    }
                }
            });

            Self {
                url: format!("http://{}", addr),
                stop,
                count,
                bodies,
                handle: Some(handle),
            }
        }

        fn request_count(&self) -> usize {
            self.count.load(Ordering::SeqCst)
        }
    }

    impl Drop for MockServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }

    fn read_request(stream: &mut TcpStream) -> Option<String> {
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        let header_end = loop {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
            match stream.read(&mut tmp) {
                Ok(0) | Err(_) => return None,
                Ok(n) => buf.extend_from_slice(&tmp[..n]),
            }
        };
        let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
        if !head.starts_with("POST /v1/chat/completions ") {
            return None;
        }
        let content_len = head
            .lines()
            .find_map(|line| {
                let lower = line.to_ascii_lowercase();
                lower
                    .strip_prefix("content-length:")
                    .and_then(|v| v.trim().parse::<usize>().ok())
            })
            .unwrap_or(0);
        while buf.len() < header_end + content_len {
            match stream.read(&mut tmp) {
                Ok(0) | Err(_) => break,
                Ok(n) => buf.extend_from_slice(&tmp[..n]),
            }
        }
        let body_end = (header_end + content_len).min(buf.len());
        Some(String::from_utf8_lossy(&buf[header_end..body_end]).into_owned())
    }

    fn write_response(stream: &mut TcpStream, spec: &MockResponse, stop: &AtomicBool) {
        let header = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
        if stream.write_all(header).is_err() {
            return;
        }
        for chunk in &spec.chunks {
            if stop.load(Ordering::SeqCst) || stream.write_all(chunk).is_err() {
                return;
            }
            let _ = stream.flush();
            thread::sleep(spec.delay);
        }
        let start = Instant::now();
        while start.elapsed() < spec.hold && !stop.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(25));
        }
    }

    fn build_core(dir: &PathBuf, url: &str) -> AppCore {
        std::fs::create_dir_all(dir).unwrap();
        let config = safe_writing_core::config::Config {
            data_dir: dir.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let mut core = AppCore::with_config_path(config, dir.join("config.toml"));
        core.update_config_fields(None, None, Some(url.to_string()), None, None, None, None)
            .unwrap();
        core
    }

    fn open_note(core: &mut AppCore) {
        core.create_file("测试本", "pw").unwrap();
        core.open_and_decrypt("测试本", "pw").unwrap();
        let idx = core.add_passage("第一章").unwrap();
        core.set_current_passage(idx).unwrap();
        core.update_passage_content(idx, "林晚推开窗，看见远处的灯塔。")
            .unwrap();
    }

    fn init_gpui(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::apply_theme("dark", cx);
        });
    }

    fn draw(vcx: &mut VisualTestContext) {
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            let _ = window.draw(cx);
            window.simulate_next_frame(cx);
        });
    }

    fn pump_until(
        vcx: &mut VisualTestContext,
        max_wait: Duration,
        mut cond: impl FnMut(&mut VisualTestContext) -> bool,
    ) -> bool {
        let start = Instant::now();
        loop {
            vcx.run_until_parked();
            vcx.background_executor
                .advance_clock(Duration::from_millis(50));
            vcx.run_until_parked();
            if cond(vcx) {
                return true;
            }
            if start.elapsed() >= max_wait {
                return false;
            }
            thread::sleep(Duration::from_millis(15));
        }
    }

    #[gpui::test]
    fn panel_sends_prompt_and_streams_markdown_reply(cx: &mut TestAppContext) {
        init_gpui(cx);
        let server = MockServer::start(|_| text_response(&["第一段", "中文续写"]));
        let tmp = tempfile::tempdir().unwrap();
        let core = build_core(&tmp.path().join("data"), &server.url);
        core.create_file("测试本", "pw").unwrap();

        let core_entity = cx.new(|_| core);
        let (view, vcx) = cx.add_window_view({
            let core_entity = core_entity.clone();
            move |window, cx| CopilotPanel::new(core_entity, window, cx)
        });

        draw(vcx);
        vcx.update(|_, app| {
            assert!(!view.read(app).is_streaming());
            view.update(app, |this, cx| {
                assert!(!this.submit_prompt("未打开文件".to_string(), cx));
            });
        });

        core_entity.update(vcx, |core, cx| {
            core.open_and_decrypt("测试本", "pw").unwrap();
            let idx = core.add_passage("第一章").unwrap();
            core.set_current_passage(idx).unwrap();
            core.update_passage_content(idx, "林晚推开窗，看见远处的灯塔。")
                .unwrap();
            cx.notify();
        });
        draw(vcx);

        vcx.update(|_, app| {
            view.update(app, |this, cx| {
                assert!(this.submit_prompt("帮我续写一段".to_string(), cx));
                assert!(this.is_streaming());
            });
            let session = core_entity.read(app).get_session().unwrap();
            assert!(
                session
                    .messages
                    .iter()
                    .any(|m| m.role == "user" && m.content == "帮我续写一段")
            );
        });
        draw(vcx);

        let finished = pump_until(vcx, Duration::from_secs(5), |vcx| {
            vcx.update(|_, app| !view.read(app).is_streaming())
        });
        assert!(finished, "stream did not finish within timeout");
        draw(vcx);

        vcx.update(|_, app| {
            let session = core_entity.read(app).get_session().unwrap();
            let assistant: Vec<_> = session
                .messages
                .iter()
                .filter(|m| m.role == "assistant")
                .collect();
            assert_eq!(assistant.len(), 1);
            assert_eq!(assistant[0].content, "第一段中文续写");
            assert!(!view.read(app).is_streaming());
            assert!(view.read(app).error.is_none());
        });
    }

    #[gpui::test]
    fn panel_aborts_in_flight_stream(cx: &mut TestAppContext) {
        init_gpui(cx);
        let server = MockServer::start(|_| MockResponse {
            chunks: vec![delta_frame("先写到这一句", false)],
            delay: Duration::from_millis(1),
            hold: Duration::from_secs(4),
        });
        let tmp = tempfile::tempdir().unwrap();
        let mut core = build_core(&tmp.path().join("data"), &server.url);
        open_note(&mut core);
        let core_entity = cx.new(|_| core);
        let (view, vcx) = cx.add_window_view({
            let core_entity = core_entity.clone();
            move |window, cx| CopilotPanel::new(core_entity, window, cx)
        });

        vcx.update(|_, app| {
            view.update(app, |this, cx| {
                assert!(this.submit_prompt("一直写下去".to_string(), cx));
            });
        });

        let got_delta = pump_until(vcx, Duration::from_secs(3), |vcx| {
            vcx.update(|_, app| !view.read(app).streaming_text.is_empty())
        });
        assert!(got_delta, "expected first streaming delta before abort");

        vcx.update(|_, app| {
            view.update(app, |this, cx| this.abort(cx));
            assert!(view.read(app).abort_requested);
        });

        let stopped = pump_until(vcx, Duration::from_secs(2), |vcx| {
            vcx.update(|_, app| !view.read(app).is_streaming())
        });
        assert!(stopped, "stream did not stop promptly after abort");

        vcx.update(|_, app| {
            let panel = view.read(app);
            assert!(!panel.is_streaming());
            assert!(panel.streaming_text.is_empty());
            assert!(panel.error.is_none());
            let session = core_entity.read(app).get_session().unwrap();
            let assistant: Vec<_> = session
                .messages
                .iter()
                .filter(|m| m.role == "assistant")
                .collect();
            assert_eq!(assistant.len(), 1, "partial reply recorded exactly once");
            assert_eq!(assistant[0].content, "先写到这一句");
        });
        draw(vcx);
    }

    #[gpui::test]
    fn panel_runs_auto_tool_then_continues(cx: &mut TestAppContext) {
        init_gpui(cx);
        let server = MockServer::start(|idx| match idx {
            0 => text_response(&[
                "<<TOOL_CALL{\"name\": \"read_passage\", \"arguments\": {\"passage_index\": 0}}TOOL_CALL>>",
            ]),
            1 => text_response(&["已读完第 1 章。"]),
            _ => text_response(&["额外回复"]),
        });
        let tmp = tempfile::tempdir().unwrap();
        let mut core = build_core(&tmp.path().join("data"), &server.url);
        open_note(&mut core);
        let core_entity = cx.new(|_| core);
        let (view, vcx) = cx.add_window_view({
            let core_entity = core_entity.clone();
            move |window, cx| CopilotPanel::new(core_entity, window, cx)
        });

        vcx.update(|_, app| {
            view.update(app, |this, cx| {
                assert!(this.submit_prompt("先读一下第一章".to_string(), cx));
            });
        });

        let finished = pump_until(vcx, Duration::from_secs(8), |vcx| {
            vcx.update(|_, app| {
                !view.read(app).is_streaming()
                    && core_entity
                        .read(app)
                        .get_session()
                        .map(|s| {
                            s.messages
                                .iter()
                                .any(|m| m.content.contains("已读完第 1 章。"))
                        })
                        .unwrap_or(false)
            })
        });
        assert!(finished, "auto tool + continuation did not finish");
        draw(vcx);

        assert_eq!(
            server.request_count(),
            2,
            "exactly one continuation request"
        );
        vcx.update(|_, app| {
            let session = core_entity.read(app).get_session().unwrap();
            let roles: Vec<&str> = session.messages.iter().map(|m| m.role.as_str()).collect();
            assert_eq!(roles, vec!["user", "assistant", "tool", "assistant"]);
            let tc_msg = &session.messages[1];
            assert!(!tc_msg.content.contains("TOOL_CALL"));
            let tcs = tc_msg.tool_calls.as_ref().unwrap();
            assert_eq!(tcs.len(), 1);
            assert_eq!(tcs[0].tool_name, "read_passage");
            assert_eq!(tcs[0].status, ToolCallStatus::Executed);
            assert_eq!(session.messages[2].role, "tool");
            assert!(!session.messages[2].content.is_empty());
            assert_eq!(session.messages[3].content, "已读完第 1 章。");
        });

        let bodies = server.bodies.lock().unwrap();
        assert_eq!(bodies.len(), 2);
        assert!(
            bodies[1].contains("[Tool result for"),
            "continuation request includes tool result message: {}",
            bodies[1]
        );
        assert!(bodies[1].contains("林晚推开窗"));
    }

    #[gpui::test]
    fn panel_pending_tool_requires_approval(cx: &mut TestAppContext) {
        init_gpui(cx);
        let server = MockServer::start(|idx| match idx {
            0 => text_response(&[
                "<<TOOL_CALL{\"name\": \"set_kv\", \"arguments\": {\"key\": \"world\", \"value\": \"sword\"}}TOOL_CALL>>",
            ]),
            1 => text_response(&["好的，已记住"]),
            _ => text_response(&["额外回复"]),
        });
        let tmp = tempfile::tempdir().unwrap();
        let mut core = build_core(&tmp.path().join("data"), &server.url);
        open_note(&mut core);
        let core_entity = cx.new(|_| core);
        let (view, vcx) = cx.add_window_view({
            let core_entity = core_entity.clone();
            move |window, cx| CopilotPanel::new(core_entity, window, cx)
        });

        vcx.update(|_, app| {
            view.update(app, |this, cx| {
                assert!(this.submit_prompt("记住这把剑".to_string(), cx));
            });
        });

        let reached_pending = pump_until(vcx, Duration::from_secs(5), |vcx| {
            vcx.update(|_, app| {
                !view.read(app).is_streaming()
                    && !core_entity
                        .read(app)
                        .get_pending_tool_calls()
                        .unwrap_or_default()
                        .is_empty()
            })
        });
        assert!(
            reached_pending,
            "expected pending tool call after first turn"
        );
        draw(vcx);

        let tool_id = vcx.update(|_, app| {
            let pending = core_entity.read(app).get_pending_tool_calls().unwrap();
            assert_eq!(pending.len(), 1);
            assert_eq!(pending[0].tool_name, "set_kv");
            pending[0].id.clone()
        });

        // Give any erroneous auto-continuation a chance to fire; none should happen.
        for _ in 0..8 {
            vcx.run_until_parked();
            vcx.background_executor
                .advance_clock(Duration::from_millis(50));
            thread::sleep(Duration::from_millis(15));
        }
        assert_eq!(server.request_count(), 1, "no auto request before approval");

        vcx.update(|_, app| {
            view.update(app, |this, cx| {
                this.confirm_pending_tool(&tool_id, cx);
            });
        });

        let continued = pump_until(vcx, Duration::from_secs(5), |vcx| {
            vcx.update(|_, app| {
                !view.read(app).is_streaming()
                    && core_entity
                        .read(app)
                        .get_session()
                        .map(|s| s.messages.iter().any(|m| m.content == "好的，已记住"))
                        .unwrap_or(false)
            })
        });
        assert!(continued, "continuation after approval did not finish");
        draw(vcx);

        vcx.update(|_, app| {
            let core = core_entity.read(app);
            assert!(core.get_pending_tool_calls().unwrap().is_empty());
            let kv = core.get_kv_store().unwrap();
            assert!(kv.iter().any(|e| e.key == "world" && e.value == "sword"));
            let session = core.get_session().unwrap();
            assert!(session.messages.iter().any(|m| m.role == "tool"));
            assert!(session.messages.iter().any(|m| m.content == "好的，已记住"));
        });
        assert_eq!(server.request_count(), 2);
    }
}
