use std::{cell::RefCell, rc::Rc};

use gpui::{
    App, AppContext as _, FocusHandle, Focusable as _, InteractiveElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_kit::component::{
    Sizable as _, WindowExt as _,
    button::{Button, ButtonVariant, ButtonVariants as _},
    dialog::AlertDialog,
    dialog::DialogButtonProps,
    h_flex,
    input::{Input, InputState, Textarea, TextareaState},
    theme::Theme,
    v_flex,
};
use safe_writing_core::{FileMode, config::Config, core::ConfigUpdate};

type DialogOkAction = Rc<dyn Fn(&mut Window, &mut App) -> bool>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasswordPromptMode {
    NewFile,
    Unlock,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkEditAction {
    Apply(String),
    Remove,
}

fn field_label(text: impl Into<SharedString>, cx: &App) -> gpui::Div {
    div()
        .text_size(px(12.))
        .text_color(Theme::global(cx).colors.muted_foreground)
        .child(text.into())
}

fn focus_input(input: &gpui::Entity<InputState>, window: &mut Window, cx: &mut App) {
    let fh: FocusHandle = input.focus_handle(cx);
    window.focus(&fh, cx);
}

pub fn open_password_prompt(
    window: &mut Window,
    cx: &mut App,
    mode: PasswordPromptMode,
    filename: &str,
    on_submit: impl Fn(String, Option<String>, &mut Window, &mut App) -> Result<(), String> + 'static,
) {
    let title = match mode {
        PasswordPromptMode::NewFile => "Create New File".to_string(),
        PasswordPromptMode::Unlock => format!("Unlock: {filename}"),
    };

    let pw = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder("Enter password")
            .masked(true)
            .default_value("")
    });
    let confirm_pw = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder("Confirm password")
            .masked(true)
            .default_value("")
    });
    let new_pw1 = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder("Enter new password")
            .masked(true)
            .default_value("")
    });
    let new_pw2 = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder("Confirm new password")
            .masked(true)
            .default_value("")
    });

    let show_change = Rc::new(std::cell::Cell::new(false));
    let focus_new_once = Rc::new(std::cell::Cell::new(false));
    let err: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let on_submit = Rc::new(on_submit);
    let first = Rc::new(std::cell::Cell::new(true));

    // Shared submit closure returning `true` to close dialog, `false` to stay open.
    let ok_action: DialogOkAction = {
        let pw = pw.clone();
        let confirm_pw = confirm_pw.clone();
        let new_pw1 = new_pw1.clone();
        let new_pw2 = new_pw2.clone();
        let show_change = show_change.clone();
        let err = err.clone();
        let on_submit = on_submit.clone();
        Rc::new(move |window, cx| {
            let p1 = pw.read(cx).value().to_string();
            let p2 = confirm_pw.read(cx).value().to_string();
            let n1 = new_pw1.read(cx).value().to_string();
            let n2 = new_pw2.read(cx).value().to_string();
            let show = show_change.get();
            let result: Result<(String, Option<String>), String> = match mode {
                PasswordPromptMode::NewFile => {
                    if p1.is_empty() {
                        Err("Password required".to_string())
                    } else if p1 != p2 {
                        Err("Passwords do not match".to_string())
                    } else {
                        Ok((p1, None))
                    }
                }
                PasswordPromptMode::Unlock => {
                    if p1.is_empty() {
                        Err("Password required".to_string())
                    } else if show {
                        if n1.is_empty() {
                            Err("New password required".to_string())
                        } else if n1 != n2 {
                            Err("New passwords do not match".to_string())
                        } else {
                            Ok((p1, Some(n1)))
                        }
                    } else {
                        Ok((p1, None))
                    }
                }
            };
            match result {
                Ok((a, b)) => match on_submit(a, b, window, cx) {
                    Ok(()) => true,
                    Err(e) => {
                        *err.borrow_mut() = Some(e);
                        false
                    }
                },
                Err(e) => {
                    *err.borrow_mut() = Some(e);
                    false
                }
            }
        })
    };

    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            focus_input(&pw, window, cx);
        }
        if focus_new_once.replace(false) {
            focus_input(&new_pw1, window, cx);
        }

        let show = show_change.get();
        let ok_label = match mode {
            PasswordPromptMode::NewFile => "Create",
            PasswordPromptMode::Unlock if show => "Change",
            PasswordPromptMode::Unlock => "Unlock",
        };

        let mut content = v_flex().w_full().gap_3();
        if let Some(e) = err.borrow().clone() {
            content = content.child(
                div()
                    .id("password-dialog-error")
                    .debug_selector(|| "password-dialog-error".to_string())
                    .text_size(px(12.))
                    .text_color(Theme::global(cx).colors.danger)
                    .child(e),
            );
        }

        content = content.child(
            v_flex().gap_1().child(field_label("Password", cx)).child(
                div()
                    .w_full()
                    .debug_selector(|| "password-input-field".to_string())
                    .child(Input::new(&pw).w_full().mask_toggle()),
            ),
        );

        match mode {
            PasswordPromptMode::NewFile => {
                content = content.child(
                    v_flex()
                        .gap_1()
                        .child(field_label("Confirm Password", cx))
                        .child(Input::new(&confirm_pw).w_full().mask_toggle()),
                );
            }
            PasswordPromptMode::Unlock => {
                if show {
                    content = content
                        .child(
                            v_flex()
                                .gap_1()
                                .child(field_label("New Password", cx))
                                .child(
                                    div()
                                        .w_full()
                                        .debug_selector(|| "new-password-field".to_string())
                                        .child(Input::new(&new_pw1).w_full().mask_toggle()),
                                ),
                        )
                        .child(
                            v_flex()
                                .gap_1()
                                .child(field_label("Confirm New Password", cx))
                                .child(
                                    div()
                                        .w_full()
                                        .debug_selector(|| "confirm-new-password-field".to_string())
                                        .child(Input::new(&new_pw2).w_full().mask_toggle()),
                                ),
                        );
                } else {
                    let sc = show_change.clone();
                    let fn_once = focus_new_once.clone();
                    content = content.child(
                        div()
                            .id("change-password-toggle")
                            .debug_selector(|| "change-password-toggle".to_string())
                            .py_1()
                            .text_size(px(12.))
                            .text_color(Theme::global(cx).colors.primary)
                            .cursor_pointer()
                            .hover(|s| s.underline())
                            .child("Change Password")
                            .on_click(move |_ev, window, _cx| {
                                sc.set(true);
                                fn_once.set(true);
                                window.refresh();
                            }),
                    );
                }
            }
        }

        let ok_for_btn = ok_action.clone();
        let ok_for_key = ok_action.clone();
        dialog
            .w(px(440.))
            .title(title.clone())
            .child(content)
            .button_props(
                DialogButtonProps::default().on_ok(move |_ev, window, cx| ok_for_key(window, cx)),
            )
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        div()
                            .id("password-cancel")
                            .px_3()
                            .py_1p5()
                            .rounded(px(6.))
                            .text_size(px(13.))
                            .text_color(Theme::global(cx).colors.foreground)
                            .bg(Theme::global(cx).colors.secondary)
                            .cursor_pointer()
                            .hover(|s| s.bg(Theme::global(cx).colors.secondary_hover))
                            .child("Cancel")
                            .on_click(|_ev, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        div()
                            .id("password-submit")
                            .debug_selector(|| "password-dialog-submit".to_string())
                            .px_3()
                            .py_1p5()
                            .rounded(px(6.))
                            .text_size(px(13.))
                            .text_color(Theme::global(cx).colors.primary_foreground)
                            .bg(Theme::global(cx).colors.primary)
                            .cursor_pointer()
                            .hover(|s| s.bg(Theme::global(cx).colors.primary_hover))
                            .child(ok_label)
                            .on_click(move |_ev, window, cx| {
                                if ok_for_btn(window, cx) {
                                    window.close_dialog(cx);
                                } else {
                                    window.refresh();
                                }
                            }),
                    ),
            )
    });
}

#[allow(clippy::too_many_arguments)]
pub fn open_text_prompt(
    window: &mut Window,
    cx: &mut App,
    title: &str,
    label: &str,
    initial: &str,
    placeholder: &str,
    allow_empty: bool,
    multiline: bool,
    on_submit: impl Fn(String, &mut Window, &mut App) + 'static,
) {
    let input = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .default_value(initial)
    });
    let textarea = multiline.then(|| {
        cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(placeholder)
                .rows(4)
                .default_value(initial)
        })
    });
    let err: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let on_submit = Rc::new(on_submit);
    let title = title.to_string();
    let label = label.to_string();
    let first = Rc::new(std::cell::Cell::new(true));

    // Shared submit path used by BOTH Enter (host Confirm action) and the OK button click.
    // Closes the prompt dialog before invoking on_submit so chained dialogs stay open.
    let submit: DialogOkAction = {
        let input = input.clone();
        let textarea = textarea.clone();
        let err = err.clone();
        let on_submit = on_submit.clone();
        Rc::new(move |window, cx| {
            let value = if let Some(ta) = &textarea {
                ta.read(cx).value().to_string()
            } else {
                input.read(cx).value().to_string()
            };
            if !allow_empty && value.trim().is_empty() {
                *err.borrow_mut() = Some("内容不能为空".to_string());
                return false;
            }
            window.close_dialog(cx);
            on_submit(value, window, cx);
            false
        })
    };

    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            if let Some(ta) = &textarea {
                let fh = ta.focus_handle(cx);
                window.focus(&fh, cx);
            } else {
                focus_input(&input, window, cx);
            }
        }
        let err_text = err.borrow().clone();
        let mut content = v_flex()
            .w_full()
            .gap_2()
            .child(field_label(label.clone(), cx));
        content = if let Some(ta) = &textarea {
            content.child(
                div()
                    .w_full()
                    .debug_selector(|| "text-prompt-input".to_string())
                    .child(Textarea::new(ta).w_full()),
            )
        } else {
            content.child(
                div()
                    .w_full()
                    .debug_selector(|| "text-prompt-input".to_string())
                    .child(Input::new(&input).w_full()),
            )
        };
        if let Some(e) = err_text {
            content = content.child(
                div()
                    .debug_selector(|| "text-prompt-error".to_string())
                    .text_size(px(12.))
                    .text_color(Theme::global(cx).colors.danger)
                    .child(e),
            );
        }
        let colors = Theme::global(cx).colors;
        let submit_for_click = submit.clone();
        let submit_for_key = submit.clone();
        dialog
            .w(px(480.))
            .title(title.clone())
            .child(content)
            .button_props(
                DialogButtonProps::default()
                    .on_ok(move |_ev, window, cx| submit_for_key(window, cx)),
            )
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        div()
                            .id("text-prompt-cancel-btn")
                            .debug_selector(|| "text-prompt-cancel".to_string())
                            .px_3()
                            .py_1p5()
                            .rounded(px(6.))
                            .text_size(px(13.))
                            .text_color(colors.foreground)
                            .bg(colors.secondary)
                            .cursor_pointer()
                            .hover(move |s| s.bg(colors.secondary_hover))
                            .child("Cancel")
                            .on_click(|_ev, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        div()
                            .id("text-prompt-ok-btn")
                            .debug_selector(|| "text-prompt-ok".to_string())
                            .px_3()
                            .py_1p5()
                            .rounded(px(6.))
                            .text_size(px(13.))
                            .text_color(colors.primary_foreground)
                            .bg(colors.primary)
                            .cursor_pointer()
                            .hover(move |s| s.bg(colors.primary_hover))
                            .child("确定")
                            .on_click(move |_ev, window, cx| {
                                submit_for_click(window, cx);
                            }),
                    ),
            )
    });
}

pub fn open_confirm(
    window: &mut Window,
    cx: &mut App,
    title: &str,
    message: &str,
    ok_text: &str,
    danger: bool,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) {
    let title = title.to_string();
    let message = message.to_string();
    let ok_text = ok_text.to_string();
    let on_confirm = Rc::new(on_confirm);
    window.open_alert_dialog(cx, move |alert: AlertDialog, _window, _cx| {
        let on_confirm = on_confirm.clone();
        let mut a = alert
            .title(title.clone())
            .description(message.clone())
            .ok_text(ok_text.clone())
            .show_cancel(true);
        if danger {
            a = a.ok_variant(ButtonVariant::Danger);
        } else {
            a = a.ok_variant(ButtonVariant::Primary);
        }
        a.on_ok(move |_ev, window, cx| {
            on_confirm(window, cx);
            true
        })
    });
}

pub fn open_link_editor(
    window: &mut Window,
    cx: &mut App,
    current_url: Option<String>,
    on_action: impl Fn(LinkEditAction, &mut Window, &mut App) + 'static,
) {
    let input = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder("https://example.com")
            .default_value(current_url.unwrap_or_default())
    });
    let on_action = Rc::new(on_action);
    let first = Rc::new(std::cell::Cell::new(true));
    let apply_shared: DialogOkAction = {
        let input = input.clone();
        let on_action = on_action.clone();
        Rc::new(move |window, cx| {
            let url = input.read(cx).value().to_string();
            window.close_dialog(cx);
            on_action(LinkEditAction::Apply(url), window, cx);
            false
        })
    };
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            focus_input(&input, window, cx);
        }
        let apply_cb = apply_shared.clone();
        let apply_btn = apply_shared.clone();
        let remove_cb = on_action.clone();
        dialog
            .w(px(460.))
            .title("编辑链接")
            .child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .child(field_label("链接地址", cx))
                    .child(Input::new(&input).w_full()),
            )
            .button_props(
                DialogButtonProps::default().on_ok(move |_ev, window, cx| apply_cb(window, cx)),
            )
            .footer(
                h_flex()
                    .w_full()
                    .justify_between()
                    .child(
                        Button::new("link-remove")
                            .small()
                            .label("移除链接")
                            .on_click(move |_ev, window, cx| {
                                window.close_dialog(cx);
                                remove_cb(LinkEditAction::Remove, window, cx);
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("link-cancel")
                                    .small()
                                    .label("Cancel")
                                    .on_click(|_ev, window, cx| window.close_dialog(cx)),
                            )
                            .child(
                                Button::new("link-apply")
                                    .small()
                                    .primary()
                                    .label("应用")
                                    .on_click(move |_ev, window, cx| {
                                        apply_btn(window, cx);
                                    }),
                            ),
                    ),
            )
    });
}

pub fn open_settings_dialog(
    window: &mut Window,
    cx: &mut App,
    config: &Config,
    on_save: impl Fn(ConfigUpdate, &mut Window, &mut App) + 'static,
) {
    let data_dir = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder("Enter directory path...")
            .default_value(config.data_dir.clone())
    });
    let err: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let on_save = Rc::new(on_save);
    let first = Rc::new(std::cell::Cell::new(true));

    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            focus_input(&data_dir, window, cx);
        }
        let err_text = err.borrow().clone();
        let mut content = v_flex()
            .w_full()
            .gap_2()
            .child(field_label("Working Directory", cx))
            .child(Input::new(&data_dir).w_full());
        if let Some(e) = err_text {
            content = content.child(
                div()
                    .text_size(px(12.))
                    .text_color(Theme::global(cx).colors.danger)
                    .child(e),
            );
        }
        let on_save = on_save.clone();
        let data_dir = data_dir.clone();
        let err = err.clone();
        dialog.w(px(460.)).title("Settings").child(content).footer(
            h_flex()
                .w_full()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("settings-cancel")
                        .small()
                        .label("Cancel")
                        .on_click(|_ev, window, cx| window.close_dialog(cx)),
                )
                .child(
                    Button::new("settings-save")
                        .small()
                        .primary()
                        .label("Save")
                        .on_click(move |_ev, window, cx| {
                            let dir = data_dir.read(cx).value().trim().to_string();
                            if dir.is_empty() {
                                *err.borrow_mut() =
                                    Some("Working Directory cannot be empty".into());
                                window.refresh();
                                return;
                            }
                            window.close_dialog(cx);
                            on_save(
                                ConfigUpdate {
                                    data_dir: Some(dir),
                                    ..Default::default()
                                },
                                window,
                                cx,
                            );
                        }),
                ),
        )
    });
}

pub fn open_unsaved_prompt(
    window: &mut Window,
    cx: &mut App,
    message: &str,
    on_save: impl Fn(&mut Window, &mut App) + 'static,
    on_discard: impl Fn(&mut Window, &mut App) + 'static,
) {
    let message = message.to_string();
    let on_save = Rc::new(on_save);
    let on_discard = Rc::new(on_discard);
    window.open_dialog(cx, move |dialog, _window, _cx| {
        let save_cb = on_save.clone();
        let discard_cb = on_discard.clone();
        dialog
            .w(px(480.))
            .title("Unsaved Changes")
            .child(div().py_2().text_size(px(13.)).child(message.clone()))
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("unsaved-cancel")
                            .small()
                            .label("Cancel")
                            .on_click(|_ev, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("unsaved-discard")
                            .small()
                            .danger()
                            .label("Discard")
                            .on_click(move |_ev, window, cx| {
                                window.close_dialog(cx);
                                discard_cb(window, cx);
                            }),
                    )
                    .child(
                        Button::new("unsaved-save")
                            .small()
                            .primary()
                            .label("Save")
                            .on_click(move |_ev, window, cx| {
                                window.close_dialog(cx);
                                save_cb(window, cx);
                            }),
                    ),
            )
    });
}

pub fn open_new_file_password_prompt(
    window: &mut Window,
    cx: &mut App,
    filename: &str,
    on_submit: impl Fn(String, FileMode, &mut Window, &mut App) -> Result<(), String> + 'static,
) {
    let title = format!("Create New File: {filename}");
    let pw = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder("Enter password")
            .masked(true)
            .default_value("")
    });
    let confirm_pw = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder("Confirm password")
            .masked(true)
            .default_value("")
    });

    let selected_mode = Rc::new(std::cell::Cell::new(FileMode::Article));
    let err: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let on_submit = Rc::new(on_submit);
    let first = Rc::new(std::cell::Cell::new(true));

    let submit: DialogOkAction = {
        let pw = pw.clone();
        let confirm_pw = confirm_pw.clone();
        let selected_mode = selected_mode.clone();
        let err = err.clone();
        let on_submit = on_submit.clone();
        Rc::new(move |window, cx| {
            let p1 = pw.read(cx).value().to_string();
            let p2 = confirm_pw.read(cx).value().to_string();
            if p1.is_empty() {
                *err.borrow_mut() = Some("Password required".to_string());
                return false;
            }
            if p1 != p2 {
                *err.borrow_mut() = Some("Passwords do not match".to_string());
                return false;
            }
            match on_submit(p1, selected_mode.get(), window, cx) {
                Ok(()) => true,
                Err(e) => {
                    *err.borrow_mut() = Some(e);
                    false
                }
            }
        })
    };

    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            focus_input(&pw, window, cx);
        }
        let cur_mode = selected_mode.get();
        let colors = Theme::global(cx).colors;
        let mut content = v_flex()
            .w_full()
            .gap_3()
            .child(
                v_flex().gap_1().child(field_label("File Mode", cx)).child(
                    h_flex()
                        .gap_2()
                        .child(
                            div()
                                .id("mode-select-article")
                                .debug_selector(|| "mode-select-article".to_string())
                                .px_3()
                                .py_1p5()
                                .rounded(px(6.))
                                .text_size(px(13.))
                                .cursor_pointer()
                                .bg(if cur_mode == FileMode::Article {
                                    colors.primary
                                } else {
                                    colors.secondary
                                })
                                .text_color(if cur_mode == FileMode::Article {
                                    colors.primary_foreground
                                } else {
                                    colors.foreground
                                })
                                .child("Article")
                                .on_click({
                                    let m = selected_mode.clone();
                                    move |_ev, window, _cx| {
                                        m.set(FileMode::Article);
                                        window.refresh();
                                    }
                                }),
                        )
                        .child(
                            div()
                                .id("mode-select-chat")
                                .debug_selector(|| "mode-select-chat".to_string())
                                .px_3()
                                .py_1p5()
                                .rounded(px(6.))
                                .text_size(px(13.))
                                .cursor_pointer()
                                .bg(if cur_mode == FileMode::Chat {
                                    colors.primary
                                } else {
                                    colors.secondary
                                })
                                .text_color(if cur_mode == FileMode::Chat {
                                    colors.primary_foreground
                                } else {
                                    colors.foreground
                                })
                                .child("Chat")
                                .on_click({
                                    let m = selected_mode.clone();
                                    move |_ev, window, _cx| {
                                        m.set(FileMode::Chat);
                                        window.refresh();
                                    }
                                }),
                        ),
                ),
            )
            .child(
                v_flex().gap_1().child(field_label("Password", cx)).child(
                    div()
                        .w_full()
                        .debug_selector(|| "newfile-password-field".to_string())
                        .child(Input::new(&pw).w_full().mask_toggle()),
                ),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(field_label("Confirm Password", cx))
                    .child(
                        div()
                            .w_full()
                            .debug_selector(|| "newfile-confirm-field".to_string())
                            .child(Input::new(&confirm_pw).w_full().mask_toggle()),
                    ),
            );

        if let Some(e) = err.borrow().clone() {
            content = content.child(
                div()
                    .id("password-dialog-error")
                    .debug_selector(|| "password-dialog-error".to_string())
                    .text_size(px(12.))
                    .text_color(colors.danger)
                    .child(e),
            );
        }

        let submit_btn = submit.clone();
        let submit_key = submit.clone();
        dialog
            .w(px(440.))
            .title(title.clone())
            .child(content)
            .button_props(
                DialogButtonProps::default().on_ok(move |_ev, window, cx| submit_key(window, cx)),
            )
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        div()
                            .id("password-cancel")
                            .px_3()
                            .py_1p5()
                            .rounded(px(6.))
                            .text_size(px(13.))
                            .text_color(colors.foreground)
                            .bg(colors.secondary)
                            .cursor_pointer()
                            .hover(move |s| s.bg(colors.secondary_hover))
                            .child("Cancel")
                            .on_click(|_ev, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        div()
                            .id("password-submit")
                            .debug_selector(|| "password-dialog-submit".to_string())
                            .px_3()
                            .py_1p5()
                            .rounded(px(6.))
                            .text_size(px(13.))
                            .text_color(colors.primary_foreground)
                            .bg(colors.primary)
                            .cursor_pointer()
                            .hover(|s| s.bg(colors.primary_hover))
                            .child("Create")
                            .on_click(move |_ev, window, cx| {
                                if submit_btn(window, cx) {
                                    window.close_dialog(cx);
                                } else {
                                    window.refresh();
                                }
                            }),
                    ),
            )
    });
}
