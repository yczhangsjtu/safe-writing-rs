use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

use gpui::{
    AppContext as _, Entity, EntityInputHandler, ExternalPaths, Focusable as _, TestAppContext,
    VisualTestContext,
};
use gpui_kit::base::Root;
use gpui_kit::component::WindowExt as _;
use safe_writing_core::{AppCore, FileMode, config::Config};

use crate::{
    SafeWritingView, build_core,
    dialogs::{self, LinkEditAction},
    images::{distinct_sample_png, sample_illustration_png},
};

fn init_test_app(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::apply_theme("dark", cx);
        markdown_editor::init(cx);
    });
}

fn make_core_in_dir(dir: &Path) -> (AppCore, PathBuf) {
    build_core(Some(dir)).unwrap()
}

fn make_session_core(dir: &Path, seed: bool) -> (AppCore, PathBuf) {
    let (core, _idx, _src) = crate::prepare_session(dir, "测试笔记本", "pw-secret", seed).unwrap();
    let config_path = dir.join("config.toml");
    (core, config_path)
}

fn mount_root(
    cx: &mut TestAppContext,
    core: AppCore,
    config_path: PathBuf,
) -> (Entity<SafeWritingView>, &mut VisualTestContext) {
    let slot: Rc<RefCell<Option<Entity<SafeWritingView>>>> = Rc::new(RefCell::new(None));
    let slot_c = slot.clone();
    let (_root, vcx) = cx.add_window_view(move |window, cx| {
        let view = cx.new(|cx| SafeWritingView::new(window, cx, core, config_path));
        *slot_c.borrow_mut() = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = slot.borrow().clone().expect("view in slot");
    (view, vcx)
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| {
        let _ = window.draw(cx);
        window.simulate_next_frame(cx);
    });
}

fn type_chinese(view: &Entity<SafeWritingView>, vcx: &mut VisualTestContext, text: &str) {
    let editor = vcx.update(|_, cx| view.read(cx).editor.clone());
    vcx.update(|window, cx| {
        let focus = editor.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        editor.update(cx, |ed, cx| {
            EntityInputHandler::replace_text_in_range(ed, None, text, window, cx);
        });
    });
    vcx.run_until_parked();
}

#[gpui::test]
fn welcome_create_unlock_lock_and_password_guard(cx: &mut TestAppContext) {
    init_test_app(cx);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let (core, config_path) = make_core_in_dir(&dir);
    let (view, vcx) = mount_root(cx, core, config_path);
    draw(vcx);
    assert!(!vcx.update(|_, cx| view.read(cx).has_session(cx)));

    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.create_and_open_file("第一本", "pw123", cx).unwrap();
        });
    });
    draw(vcx);
    assert!(vcx.update(|_, cx| view.read(cx).has_session(cx)));
    assert!(dir.join("第一本.safe").exists());

    type_chinese(&view, vcx, "第一章正文测试内容。");
    assert!(vcx.update(|_, cx| view.read(cx).is_dirty(cx)));

    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.save(cx).unwrap();
            assert!(!this.is_dirty(cx));
        });
    });
    let live_md = vcx.update(|_, cx| view.read(cx).editor.read(cx).source());
    assert!(live_md.contains("第一章正文测试内容。"));

    let mut fresh = AppCore::with_config_path(
        Config {
            data_dir: dir.to_string_lossy().into_owned(),
            ..Default::default()
        },
        dir.join("config.toml"),
    );
    fresh.open_and_decrypt("第一本", "pw123").unwrap();
    let disk_md = fresh.get_passages().unwrap()[0].content.clone();
    assert_eq!(disk_md, live_md);

    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.lock_current_file(window, cx);
        });
    });
    draw(vcx);
    assert!(!vcx.update(|_, cx| view.read(cx).has_session(cx)));

    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            assert!(
                this.open_file_with_password("第一本", "wrong-pw", None, cx)
                    .is_err()
            );
            assert!(!this.has_session(cx));
            this.open_file_with_password("第一本", "pw123", Some("new-pw".to_string()), cx)
                .unwrap();
        });
    });
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).editor.read(cx).source()),
        live_md
    );

    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.create_and_open_file("第二本", "pw456", cx).unwrap();
            assert_eq!(this.core.read(cx).get_current_file().unwrap(), "第二本");
            assert!(
                this.open_file_with_password("第一本", "pw123", None, cx)
                    .is_err()
            );
            assert_eq!(this.core.read(cx).get_current_file().unwrap(), "第二本");
            assert!(this.has_session(cx));
        });
    });
}

#[gpui::test]
fn passage_crud_switch_move_and_delete(cx: &mut TestAppContext) {
    init_test_app(cx);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let (core, config_path) = make_session_core(&dir, false);
    let (view, vcx) = mount_root(cx, core, config_path);
    draw(vcx);

    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            let second = this.create_passage("第二章", cx).unwrap();
            assert_eq!(second, 1);
        });
    });
    type_chinese(&view, vcx, "第二章专属文本");
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.create_passage("第三章", cx).unwrap();
            assert_eq!(this.passage_index, 2);
            this.switch_passage(1, cx).unwrap();
        });
    });
    let p1_md = vcx.update(|_, cx| view.read(cx).editor.read(cx).source());
    assert!(
        p1_md.contains("第二章专属文本"),
        "chapter isolated: {p1_md}"
    );
    assert!(!p1_md.contains("第一章"));

    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.create_passage("第四章", cx).unwrap();
        });
    });
    type_chinese(&view, vcx, "第四章移动标记XYZ");
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            let before_idx = this.passage_index;
            this.move_passage_by(-1, cx);
            let passages = this.core.read(cx).get_passages().unwrap();
            assert_eq!(this.passage_index, before_idx - 1);
            assert!(passages[this.passage_index].title.contains("第四章"));
            assert!(
                passages[this.passage_index]
                    .content
                    .contains("第四章移动标记XYZ")
            );
            assert!(this.editor.read(cx).source().contains("第四章移动标记XYZ"));

            this.move_passage_by(1, cx);
            let passages = this.core.read(cx).get_passages().unwrap();
            assert!(
                passages[this.passage_index]
                    .content
                    .contains("第四章移动标记XYZ")
            );
            assert_eq!(this.passage_index, before_idx);
        });
    });

    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            let idx = this.passage_index;
            this.core.update(cx, |core, _cx| {
                core.update_passage_title(idx, "改名后的第四章").unwrap();
            });
            this.pending_title_set = Some("改名后的第四章".to_string());
            cx.notify();
        });
    });
    draw(vcx);
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).title_input.read(cx).value().to_string()),
        "改名后的第四章"
    );

    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.switch_passage(0, cx).unwrap();
            this.delete_passage_now(0, cx);
            assert!(this.passage_index < this.core.read(cx).get_passages().unwrap().len());
        });
    });
}

#[gpui::test]
fn link_dialog_and_gallery_events_insert_and_close_modals(cx: &mut TestAppContext) {
    init_test_app(cx);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let (core, config_path) = make_session_core(&dir, true);
    let (view, vcx) = mount_root(cx, core, config_path);
    draw(vcx);

    vcx.update(|_, cx| {
        let editor = view.read(cx).editor.clone();
        editor.update(cx, |ed, cx| ed.request_link_edit(cx));
    });
    vcx.run_until_parked();
    draw(vcx);
    vcx.update(|window, cx| {
        assert!(window.has_active_dialog(cx), "link edit dialog opened");
        window.close_dialog(cx);
    });
    vcx.run_until_parked();
    draw(vcx);

    let digest = vcx.update(|_, cx| {
        let png = distinct_sample_png();
        view.update(cx, |this, cx| {
            this.core
                .update(cx, |core, _| {
                    core.insert_image(&png).map_err(|e| e.to_string())
                })
                .unwrap()
        })
    });
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.insert_markdown_at_caret(&format!("![pic]({digest})"), window, cx);
        });
    });
    draw(vcx);
    let md_after = vcx.update(|_, cx| view.read(cx).editor.read(cx).source());
    assert!(
        md_after.contains(&format!("]({digest})")),
        "image atom inserted: {md_after}"
    );

    vcx.update(|_, cx| {
        view.update(cx, |this, cx| this.open_gallery_view(cx));
    });
    draw(vcx);
    assert!(
        vcx.update(|_, cx| view.read(cx).gallery_visible && view.read(cx).gallery_view.is_some())
    );

    let gallery_digest = vcx.update(|_, cx| {
        let png = sample_illustration_png();
        let d = view
            .update(cx, |this, cx| {
                this.core.update(cx, |core, _| {
                    core.insert_image(&png).map_err(|e| e.to_string())
                })
            })
            .unwrap();
        let gal = view.read(cx).gallery_view.clone().unwrap();
        gal.update(cx, |_, cx| {
            cx.emit(crate::GalleryEvent::InsertDigest(d.clone()))
        });
        d
    });
    vcx.run_until_parked();
    draw(vcx);
    assert!(vcx.update(|_, cx| !view.read(cx).gallery_visible));
    let md_after_gal = vcx.update(|_, cx| view.read(cx).editor.read(cx).source());
    assert!(
        md_after_gal.contains(&gallery_digest),
        "gallery digest in editor: {md_after_gal}"
    );
    let core_md = vcx.update(|_, cx| {
        let v = view.read(cx);
        v.core.read(cx).get_passages().unwrap()[v.passage_index]
            .content
            .clone()
    });
    assert!(
        core_md.contains(&gallery_digest),
        "core synced with gallery insert"
    );

    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.apply_link_edit(LinkEditAction::Remove, window, cx);
        })
    });
}

#[gpui::test]
fn dirty_close_guard_and_theme_toggle(cx: &mut TestAppContext) {
    init_test_app(cx);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let (core, config_path) = make_session_core(&dir, true);
    let (view, vcx) = mount_root(cx, core, config_path);
    draw(vcx);

    // Clean close allowed.
    assert!(vcx.simulate_close());
    // Make an unsaved change via external image file drop path.
    let png_path = tmp.path().join("拖入图片.png");
    std::fs::write(&png_path, sample_illustration_png()).unwrap();
    let ext = ExternalPaths([png_path].into_iter().collect());
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.handle_external_paths(&ext, window, cx);
        });
    });
    draw(vcx);
    assert!(vcx.update(|_, cx| view.read(cx).is_dirty(cx)));
    assert!(!vcx.simulate_close(), "dirty close intercepted");
    vcx.run_until_parked();
    draw(vcx);
    vcx.update(|window, cx| {
        assert!(window.has_active_dialog(cx), "unsaved confirm dialog open");
        window.close_dialog(cx);
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.save(cx).unwrap();
        });
    });
    assert!(vcx.simulate_close(), "clean close after save allowed");

    // Toggle theme persists and updates Theme global.
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| this.toggle_theme(cx));
    });
    draw(vcx);
    let new_theme = vcx.update(|_, cx| view.read(cx).core.read(cx).get_config().theme);
    assert_eq!(new_theme, "light");
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| this.toggle_theme(cx));
    });
    draw(vcx);
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).core.read(cx).get_config().theme),
        "dark"
    );

    // Gallery inline view toggles on open and closes on passage switch.
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| this.open_gallery_view(cx));
    });
    draw(vcx);
    assert!(
        vcx.update(|_, cx| view.read(cx).gallery_visible && view.read(cx).gallery_view.is_some())
    );
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            let _ = this.switch_passage(0, cx);
        });
    });
    draw(vcx);
    assert!(!vcx.update(|_, cx| view.read(cx).gallery_visible));
}

#[gpui::test]
fn titlebar_close_button_path_uses_unsaved_guard(cx: &mut TestAppContext) {
    init_test_app(cx);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let (core, config_path) = make_session_core(&dir, false);
    let (view, vcx) = mount_root(cx, core, config_path);
    draw(vcx);

    // Dirty edit via direct passage update, then custom titlebar close handler must block and prompt.
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            let _ = this.create_passage("未保存章节", cx);
            assert!(this.is_dirty(cx));
        });
    });
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| this.request_close_window(window, cx));
    });
    vcx.run_until_parked();
    draw(vcx);
    assert!(vcx.update(|_, cx| !view.read(cx).allow_close));
    vcx.update(|window, cx| {
        assert!(
            window.has_active_dialog(cx),
            "titlebar close opened unsaved prompt"
        );
        window.close_dialog(cx);
    });
    vcx.run_until_parked();

    // Once clean, titlebar close handler closes without prompting.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.save(cx).unwrap();
            this.request_close_window(window, cx);
            assert!(this.allow_close);
        });
    });
}

#[gpui::test]
fn unlock_dialog_hides_new_password_until_change_password_clicked(cx: &mut TestAppContext) {
    use gpui::Modifiers;

    init_test_app(cx);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let (core, config_path) = make_core_in_dir(&dir);
    let (_view, vcx) = mount_root(cx, core, config_path);
    draw(vcx);

    let submitted = std::rc::Rc::new(std::cell::RefCell::new(
        Vec::<(String, Option<String>)>::new(),
    ));
    let submitted_c = submitted.clone();
    vcx.update(|window, cx| {
        dialogs::open_password_prompt(
            window,
            cx,
            dialogs::PasswordPromptMode::Unlock,
            "mybook",
            move |p, np, _w, _cx| {
                submitted_c.borrow_mut().push((p, np));
                Ok(())
            },
        );
    });
    vcx.run_until_parked();
    draw(vcx);

    assert!(vcx.debug_bounds("change-password-toggle").is_some());
    assert!(vcx.debug_bounds("new-password-field").is_none());
    assert!(vcx.debug_bounds("confirm-new-password-field").is_none());

    let pw_b = vcx.debug_bounds("password-input-field").unwrap();
    vcx.simulate_click(pw_b.center(), Modifiers::default());
    vcx.simulate_input("oldpw");

    let tgl_b = vcx.debug_bounds("change-password-toggle").unwrap();
    vcx.simulate_click(tgl_b.center(), Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);

    assert!(vcx.debug_bounds("change-password-toggle").is_none());
    assert!(vcx.debug_bounds("new-password-field").is_some());
    assert!(vcx.debug_bounds("confirm-new-password-field").is_some());

    // Empty new password shows validation error and does not submit.
    let sub_b = vcx.debug_bounds("password-dialog-submit").unwrap();
    vcx.simulate_click(sub_b.center(), Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    assert!(vcx.debug_bounds("password-dialog-error").is_some());
    assert!(submitted.borrow().is_empty());
    assert!(vcx.update(|window, cx| window.has_active_dialog(cx)));

    let n1_b = vcx.debug_bounds("new-password-field").unwrap();
    vcx.simulate_click(n1_b.center(), Modifiers::default());
    vcx.simulate_input("newpass123");
    let n2_b = vcx.debug_bounds("confirm-new-password-field").unwrap();
    vcx.simulate_click(n2_b.center(), Modifiers::default());
    vcx.simulate_input("wrong");
    let sub_b = vcx.debug_bounds("password-dialog-submit").unwrap();
    vcx.simulate_click(sub_b.center(), Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    assert!(
        submitted.borrow().is_empty(),
        "mismatched new passwords rejected"
    );
    assert!(vcx.update(|window, cx| window.has_active_dialog(cx)));

    vcx.simulate_keystrokes("ctrl-a");
    vcx.simulate_input("newpass123");
    let sub_b = vcx.debug_bounds("password-dialog-submit").unwrap();
    vcx.simulate_click(sub_b.center(), Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    assert_eq!(
        submitted.borrow().as_slice(),
        &[("oldpw".to_string(), Some("newpass123".to_string()))]
    );
    assert!(!vcx.update(|window, cx| window.has_active_dialog(cx)));

    // Second dialog without expanding Change Password submits only the password.
    let submitted_d = submitted.clone();
    vcx.update(|window, cx| {
        dialogs::open_password_prompt(
            window,
            cx,
            dialogs::PasswordPromptMode::Unlock,
            "mybook",
            move |p, np, _w, _cx| {
                submitted_d.borrow_mut().push((p, np));
                Ok(())
            },
        );
    });
    vcx.run_until_parked();
    draw(vcx);
    let pw_b = vcx.debug_bounds("password-input-field").unwrap();
    vcx.simulate_click(pw_b.center(), Modifiers::default());
    vcx.simulate_input("only-pw");
    let sub_b = vcx.debug_bounds("password-dialog-submit").unwrap();
    vcx.simulate_click(sub_b.center(), Modifiers::default());
    vcx.run_until_parked();
    assert_eq!(
        submitted.borrow().last().unwrap().clone(),
        ("only-pw".to_string(), None)
    );
}

#[gpui::test]
fn wrong_password_keeps_dialog_open_and_retry_succeeds(cx: &mut TestAppContext) {
    use gpui::Modifiers;
    init_test_app(cx);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let (core, config_path) = make_core_in_dir(&dir);
    let (view, vcx) = mount_root(cx, core, config_path);
    draw(vcx);

    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.create_and_open_file("加密本", "right-pw", cx).unwrap();
        });
    });
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| this.lock_current_file(window, cx));
    });
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.prompt_unlock_dialog("加密本", window, cx);
        });
    });
    vcx.run_until_parked();
    draw(vcx);

    let pw_b = vcx.debug_bounds("password-input-field").unwrap();
    vcx.simulate_click(pw_b.center(), Modifiers::default());
    vcx.simulate_input("wrong-pw");
    let sub_b = vcx.debug_bounds("password-dialog-submit").unwrap();
    vcx.simulate_click(sub_b.center(), Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);

    assert!(
        vcx.update(|window, cx| window.has_active_dialog(cx)),
        "wrong password must keep dialog open"
    );
    assert!(
        vcx.debug_bounds("password-dialog-error").is_some(),
        "error text shown inside dialog"
    );
    assert!(!vcx.update(|_, cx| view.read(cx).has_session(cx)));

    // Retry with the right password directly in the same dialog.
    vcx.simulate_keystrokes("ctrl-a");
    vcx.simulate_input("right-pw");
    let sub_b = vcx.debug_bounds("password-dialog-submit").unwrap();
    vcx.simulate_click(sub_b.center(), Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);

    assert!(
        !vcx.update(|window, cx| window.has_active_dialog(cx)),
        "dialog closes on success"
    );
    assert!(
        vcx.update(|_, cx| view.read(cx).has_session(cx)),
        "notebook unlocked"
    );

    // Non-dialog status messages render as dismissible bottom-right toast.
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.status = "Test error toast".into();
            this.status_is_error = true;
            cx.notify();
        });
    });
    draw(vcx);
    let t = vcx.debug_bounds("status-toast").expect("toast rendered");
    vcx.simulate_click(t.center(), Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    assert!(
        vcx.debug_bounds("status-toast").is_none(),
        "toast dismissed on click"
    );
}

fn db_dyn(vcx: &mut VisualTestContext, name: String) -> Option<gpui::Bounds<gpui::Pixels>> {
    vcx.debug_bounds(Box::leak(name.into_boxed_str()))
}

#[gpui::test]
fn new_file_dialog_choose_chat_or_default_article_mode(cx: &mut TestAppContext) {
    use gpui::Modifiers;
    init_test_app(cx);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let (core, config_path) = make_core_in_dir(&dir);
    let (view, vcx) = mount_root(cx, core, config_path);
    draw(vcx);

    // 1. Default Article mode without touching mode buttons.
    vcx.update(|window, cx| {
        let weak_view = view.downgrade();
        dialogs::open_new_file_password_prompt(
            window,
            cx,
            "默认本",
            move |password, mode, _w, cx| {
                weak_view
                    .update(cx, |this, cx| {
                        this.create_and_open_file_with_mode("默认本", &password, mode, cx)
                    })
                    .map_err(|e| e.to_string())?
            },
        );
    });
    vcx.run_until_parked();
    draw(vcx);

    let pw_b = vcx.debug_bounds("newfile-password-field").unwrap();
    vcx.simulate_click(pw_b.center(), Modifiers::default());
    vcx.simulate_input("pw1");
    let cf_b = vcx.debug_bounds("newfile-confirm-field").unwrap();
    vcx.simulate_click(cf_b.center(), Modifiers::default());
    vcx.simulate_input("pw1");
    let sub_b = vcx.debug_bounds("password-dialog-submit").unwrap();
    vcx.simulate_click(sub_b.center(), Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);

    assert!(!vcx.update(|_, cx| view.read(cx).is_chat_mode(cx)));
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).core.read(cx).get_file_mode()),
        FileMode::Article
    );
    assert!(
        !vcx.update(|_, cx| {
            view.read(cx)
                .core
                .read(cx)
                .get_passages()
                .unwrap()
                .is_empty()
        }),
        "article file gets a default passage"
    );

    // 2. Choose Chat mode by clicking mode button.
    vcx.update(|window, cx| {
        let weak_view = view.downgrade();
        dialogs::open_new_file_password_prompt(
            window,
            cx,
            "聊天本",
            move |password, mode, _w, cx| {
                weak_view
                    .update(cx, |this, cx| {
                        this.create_and_open_file_with_mode("聊天本", &password, mode, cx)
                    })
                    .map_err(|e| e.to_string())?
            },
        );
    });
    vcx.run_until_parked();
    draw(vcx);

    let chat_mode_b = vcx.debug_bounds("mode-select-chat").unwrap();
    vcx.simulate_click(chat_mode_b.center(), Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);

    let pw_b = vcx.debug_bounds("newfile-password-field").unwrap();
    vcx.simulate_click(pw_b.center(), Modifiers::default());
    vcx.simulate_input("pw2");
    let cf_b = vcx.debug_bounds("newfile-confirm-field").unwrap();
    vcx.simulate_click(cf_b.center(), Modifiers::default());
    vcx.simulate_input("pw2");
    let sub_b = vcx.debug_bounds("password-dialog-submit").unwrap();
    vcx.simulate_click(sub_b.center(), Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);

    assert!(vcx.update(|_, cx| view.read(cx).is_chat_mode(cx)));
    assert!(
        vcx.update(|_, cx| {
            view.read(cx)
                .core
                .read(cx)
                .get_passages()
                .unwrap()
                .is_empty()
        }),
        "chat file has no titled passages"
    );

    let raw_chat = std::fs::read_to_string(dir.join("聊天本.safe")).unwrap();
    assert_eq!(raw_chat.lines().count(), 3);
    assert!(!raw_chat.contains("CHAT"));

    // Reopen the earlier Article file: mode auto-detected after decryption.
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.open_file_with_password("默认本", "pw1", None, cx)
                .unwrap();
        });
    });
    draw(vcx);
    assert!(!vcx.update(|_, cx| view.read(cx).is_chat_mode(cx)));

    // Reopen the Chat file from sidebar flow: back to chat mode, no passage auto-added.
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.open_file_with_password("聊天本", "pw2", None, cx)
                .unwrap();
        });
    });
    draw(vcx);
    assert!(vcx.update(|_, cx| view.read(cx).is_chat_mode(cx)));
}

#[gpui::test]
fn chat_ui_send_markdown_edit_delete_and_scroll_to_latest_on_open(cx: &mut TestAppContext) {
    use gpui::Modifiers;
    init_test_app(cx);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let (core, config_path) = make_core_in_dir(&dir);
    let (view, vcx) = mount_root(cx, core, config_path);
    draw(vcx);

    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.create_and_open_file_with_mode("chat-ui", "pw-chat", FileMode::Chat, cx)
                .unwrap();
        });
    });
    draw(vcx);

    // Input holds plain Markdown text without rendering before send.
    let in_b = vcx.debug_bounds("chat-input-field").unwrap();
    vcx.simulate_click(in_b.center(), Modifiers::default());
    vcx.simulate_input("第一条 **加粗内容** 和 `code`");
    let raw_input = vcx.update(|_, cx| view.read(cx).chat_input.read(cx).value().to_string());
    assert_eq!(raw_input, "第一条 **加粗内容** 和 `code`");
    assert_eq!(vcx.update(|_, cx| view.read(cx).chat_messages(cx).len()), 0);
    assert!(vcx.debug_bounds("chat-md-rendered-0").is_none());

    // Click Send: appends to list and clears input; now Markdown renders.
    let send_b = vcx.debug_bounds("chat-send-btn").unwrap();
    vcx.simulate_click(send_b.center(), Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    assert_eq!(vcx.update(|_, cx| view.read(cx).chat_messages(cx).len()), 1);
    assert!(vcx.update(|_, cx| view.read(cx).chat_input.read(cx).value().is_empty()));
    let first_id = vcx.update(|_, cx| view.read(cx).chat_messages(cx)[0].id);
    draw(vcx);
    assert!(
        db_dyn(vcx, format!("chat-md-rendered-{first_id}")).is_some(),
        "sent message renders Markdown view"
    );

    // Enter sends, Shift+Enter inserts newline without sending.
    vcx.simulate_click(in_b.center(), Modifiers::default());
    vcx.simulate_input("第二段");
    vcx.simulate_keystrokes("shift-enter");
    vcx.simulate_input("换行继续");
    assert_eq!(vcx.update(|_, cx| view.read(cx).chat_messages(cx).len()), 1);
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    draw(vcx);
    let msgs = vcx.update(|_, cx| view.read(cx).chat_messages(cx));
    assert_eq!(msgs.len(), 2);
    assert!(
        msgs[1].content.contains('\n'),
        "Shift+Enter newline preserved: {}",
        msgs[1].content
    );
    let second_id = msgs[1].id;
    let second_ts = msgs[1].timestamp;

    assert!(db_dyn(vcx, format!("chat-edit-btn-{second_id}")).is_none());
    assert!(db_dyn(vcx, format!("chat-delete-btn-{second_id}")).is_none());

    let right_click_card = |vcx: &mut VisualTestContext, id: usize| -> gpui::Point<gpui::Pixels> {
        let cb = db_dyn(vcx, format!("chat-card-{id}")).expect("chat card bounds");
        let pos = cb.center();
        vcx.simulate_mouse_move(pos, None, Modifiers::default());
        draw(vcx);
        vcx.simulate_mouse_down(pos, gpui::MouseButton::Right, Modifiers::default());
        vcx.simulate_mouse_up(pos, gpui::MouseButton::Right, Modifiers::default());
        draw(vcx);
        pos
    };
    let click_at = |vcx: &mut VisualTestContext, pos: gpui::Point<gpui::Pixels>| {
        vcx.simulate_mouse_move(pos, None, Modifiers::default());
        draw(vcx);
        vcx.simulate_click(pos, Modifiers::default());
        draw(vcx);
    };

    // Right-click opens context menu near cursor; left-click outside dismisses without editing.
    let rc_pos = right_click_card(vcx, second_id);
    let menu_b = vcx
        .debug_bounds("chat-context-menu")
        .expect("context menu shown on right click");
    assert!(
        (menu_b.origin.x.as_f32() - rc_pos.x.as_f32()).abs() < 20.0
            && (menu_b.origin.y.as_f32() - rc_pos.y.as_f32()).abs() < 20.0,
        "menu opens near right-click point"
    );
    click_at(vcx, gpui::point(gpui::px(8.), gpui::px(120.)));
    assert!(vcx.debug_bounds("chat-context-menu").is_none());
    assert!(vcx.debug_bounds("chat-edit-box").is_none());

    // Edit via right-click menu and Save button clicks.
    right_click_card(vcx, second_id);
    let edit_item = vcx.debug_bounds("chat-context-edit").unwrap();
    click_at(vcx, edit_item.center());
    assert!(vcx.debug_bounds("chat-context-menu").is_none());
    assert!(vcx.debug_bounds("chat-edit-box").is_some());
    let eb = vcx.debug_bounds("chat-edit-box").unwrap();
    vcx.simulate_click(eb.center(), Modifiers::default());
    vcx.simulate_keystrokes("ctrl-a");
    vcx.simulate_input("**改好的 Markdown** 内容");
    let save_edit_b = vcx.debug_bounds("chat-save-edit").unwrap();
    vcx.simulate_click(save_edit_b.center(), Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);

    let after_edit = vcx.update(|_, cx| view.read(cx).chat_messages(cx));
    assert_eq!(after_edit.len(), 2);
    assert_eq!(after_edit[1].content, "**改好的 Markdown** 内容");
    assert_eq!(
        after_edit[1].timestamp, second_ts,
        "edit keeps original timestamp"
    );
    assert_eq!(after_edit[1].id, second_id);
    assert!(vcx.update(|_, cx| view.read(cx).editing_chat_message_id.is_none()));

    // Delete via right-click menu: Cancel first, then confirm.
    right_click_card(vcx, second_id);
    let del_item = vcx.debug_bounds("chat-context-delete").unwrap();
    click_at(vcx, del_item.center());
    assert!(vcx.debug_bounds("chat-confirm-delete").is_some());
    assert!(vcx.debug_bounds("chat-context-menu").is_none());
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| this.cancel_delete_chat_message(cx));
    });
    vcx.run_until_parked();
    draw(vcx);
    assert!(vcx.debug_bounds("chat-confirm-delete").is_none());
    assert_eq!(vcx.update(|_, cx| view.read(cx).chat_messages(cx).len()), 2);

    right_click_card(vcx, second_id);
    let del_item2 = vcx.debug_bounds("chat-context-delete").unwrap();
    click_at(vcx, del_item2.center());
    let confirm_del_b = vcx.debug_bounds("chat-confirm-delete").unwrap();
    vcx.simulate_click(confirm_del_b.center(), Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    assert_eq!(vcx.update(|_, cx| view.read(cx).chat_messages(cx).len()), 1);

    // Add enough messages to overflow the viewport, save, lock, and reopen.
    for i in 0..40 {
        vcx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.send_chat_text(&format!("长消息第 {i} 条\n第二行文字\n第三行文字"), cx)
                    .unwrap();
            });
        });
    }
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.save(cx).unwrap();
        });
    });
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| this.lock_current_file(window, cx));
    });
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.open_file_with_password("chat-ui", "pw-chat", None, cx)
                .unwrap();
        });
    });
    draw(vcx);
    draw(vcx);

    let (off_y, max_y) = vcx.update(|_, cx| {
        let s = &view.read(cx).chat_scroll;
        (s.offset().y, s.max_offset().y)
    });
    assert!(
        off_y < gpui::px(-50.0) && (off_y.abs() - max_y.abs()).abs() < gpui::px(4.0),
        "chat opens scrolled to bottom: offset_y={off_y:?} max_y={max_y:?}"
    );

    // Fresh window opening a pre-opened chat file also scrolls to bottom.
    let (fresh_core, fresh_cfg) = {
        let mut c = AppCore::with_config_path(
            Config {
                data_dir: dir.to_string_lossy().into_owned(),
                ..Default::default()
            },
            dir.join("config.toml"),
        );
        c.open_and_decrypt("chat-ui", "pw-chat").unwrap();
        (c, dir.join("config.toml"))
    };
    let (view2, vcx2) = mount_root(cx, fresh_core, fresh_cfg);
    draw(vcx2);
    draw(vcx2);
    let (off2, max2) = vcx2.update(|_, cx| {
        let s = &view2.read(cx).chat_scroll;
        (s.offset().y, s.max_offset().y)
    });
    assert!(
        off2 < gpui::px(-50.0) && (off2.abs() - max2.abs()).abs() < gpui::px(4.0),
        "fresh window chat opens at bottom: offset_y={off2:?} max_y={max2:?}"
    );
}

#[gpui::test]
fn new_file_dialog_enter_matches_confirm_button_and_full_flow(cx: &mut TestAppContext) {
    use gpui::Modifiers;
    init_test_app(cx);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let (core, config_path) = make_core_in_dir(&dir);
    let (view, vcx) = mount_root(cx, core, config_path);
    draw(vcx);

    // 1. Enter in single text prompt runs submit callback (was closing dialog silently before).
    let received: std::rc::Rc<std::cell::RefCell<Vec<String>>> =
        std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let r1 = received.clone();
    vcx.update(|window, cx| {
        dialogs::open_text_prompt(
            window,
            cx,
            "Create New File",
            "File Name",
            "",
            "Enter file name...",
            false,
            false,
            move |val, _w, _cx| r1.borrow_mut().push(val),
        );
    });
    vcx.run_until_parked();
    draw(vcx);
    let in_b = vcx.debug_bounds("text-prompt-input").unwrap();
    vcx.simulate_click(in_b.center(), Modifiers::default());
    vcx.simulate_input("from-enter");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    draw(vcx);
    assert_eq!(received.borrow().as_slice(), &["from-enter".to_string()]);
    assert!(!vcx.update(|window, cx| window.has_active_dialog(cx)));

    // 2. Clicking "确定" produces identical result.
    let r2 = received.clone();
    vcx.update(|window, cx| {
        dialogs::open_text_prompt(
            window,
            cx,
            "Create New File",
            "File Name",
            "",
            "Enter file name...",
            false,
            false,
            move |val, _w, _cx| r2.borrow_mut().push(val),
        );
    });
    vcx.run_until_parked();
    draw(vcx);
    let in_b = vcx.debug_bounds("text-prompt-input").unwrap();
    vcx.simulate_click(in_b.center(), Modifiers::default());
    vcx.simulate_input("from-click");
    let ok_b = vcx.debug_bounds("text-prompt-ok").unwrap();
    vcx.simulate_click(ok_b.center(), Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    assert_eq!(
        received.borrow().last().map(String::as_str),
        Some("from-click")
    );

    // 3. Full New File flow using ONLY Enter: Article (default mode) created.
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| this.prompt_new_notebook_flow(window, cx));
    });
    vcx.run_until_parked();
    draw(vcx);
    let in_b = vcx.debug_bounds("text-prompt-input").unwrap();
    vcx.simulate_click(in_b.center(), Modifiers::default());
    vcx.simulate_input("键盘默认文章本");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    draw(vcx);

    assert!(
        vcx.debug_bounds("mode-select-chat").is_some(),
        "Enter on filename advances to mode/password dialog instead of cancelling"
    );
    let pw_b = vcx.debug_bounds("newfile-password-field").unwrap();
    vcx.simulate_click(pw_b.center(), Modifiers::default());
    vcx.simulate_input("pw-enter-1");
    let cf_b = vcx.debug_bounds("newfile-confirm-field").unwrap();
    vcx.simulate_click(cf_b.center(), Modifiers::default());
    vcx.simulate_input("pw-enter-1");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    draw(vcx);

    assert!(!vcx.update(|window, cx| window.has_active_dialog(cx)));
    assert!(dir.join("键盘默认文章本.safe").exists());
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).core.read(cx).get_file_mode()),
        FileMode::Article
    );

    // 4. Full New File flow with Enter: click Chat mode, then Enter in password creates Chat file.
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.save(cx).unwrap();
        });
    });
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| this.prompt_new_notebook_flow(window, cx));
    });
    vcx.run_until_parked();
    draw(vcx);
    let in_b = vcx.debug_bounds("text-prompt-input").unwrap();
    vcx.simulate_click(in_b.center(), Modifiers::default());
    vcx.simulate_input("键盘聊天本");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    draw(vcx);

    let chat_b = vcx.debug_bounds("mode-select-chat").unwrap();
    vcx.simulate_click(chat_b.center(), Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    let pw_b = vcx.debug_bounds("newfile-password-field").unwrap();
    vcx.simulate_click(pw_b.center(), Modifiers::default());
    vcx.simulate_input("pw-enter-2");
    let cf_b = vcx.debug_bounds("newfile-confirm-field").unwrap();
    vcx.simulate_click(cf_b.center(), Modifiers::default());
    vcx.simulate_input("pw-enter-2");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    draw(vcx);

    assert!(!vcx.update(|window, cx| window.has_active_dialog(cx)));
    assert!(dir.join("键盘聊天本.safe").exists());
    assert!(vcx.update(|_, cx| view.read(cx).is_chat_mode(cx)));
}

#[gpui::test]
fn chat_input_font_size_scales_with_message_font_size(cx: &mut TestAppContext) {
    init_test_app(cx);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let (core, config_path) = make_core_in_dir(&dir);
    let (view, vcx) = mount_root(cx, core, config_path);
    draw(vcx);

    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.create_and_open_file_with_mode("font-chat", "pw", FileMode::Chat, cx)
                .unwrap();
        });
    });
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.core.update(cx, |core, _| {
                core.update_config_fields(Some(14.0), None, None, None, None)
                    .unwrap();
            });
        });
    });
    draw(vcx);
    draw(vcx);
    let h14 = vcx.debug_bounds("chat-input-field").unwrap().size.height;

    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.core.update(cx, |core, _| {
                core.update_config_fields(Some(28.0), None, None, None, None)
                    .unwrap();
            });
        });
    });
    draw(vcx);
    draw(vcx);
    let h28 = vcx.debug_bounds("chat-input-field").unwrap().size.height;

    let lh28 = vcx.update(|_, cx| view.read(cx).chat_input.read(cx).line_height());
    // Also compare against 14px line height measured earlier.
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.core.update(cx, |core, _| {
                core.update_config_fields(Some(14.0), None, None, None, None)
                    .unwrap();
            });
        });
    });
    draw(vcx);
    draw(vcx);
    let lh14 = vcx
        .update(|_, cx| view.read(cx).chat_input.read(cx).line_height())
        .unwrap();
    let lh28 = lh28.unwrap();
    assert!(
        lh28 >= gpui::px(40.0) && lh14 < gpui::px(25.0),
        "input layout line height tracks content font_size: lh14={lh14:?} lh28={lh28:?}"
    );
    assert!(
        h28 > h14 + gpui::px(20.0),
        "input box height grows: h14={h14:?} h28={h28:?}"
    );
}

#[gpui::test]
fn desktop_sync_incoming_rules_and_real_tcp_send(cx: &mut TestAppContext) {
    use safe_writing_core::state::sha256_hex;
    use safe_writing_core::sync::{
        IncomingFile, IncomingKind, PeerInfo, SyncEngine, SyncEvent, SyncSettings,
    };

    init_test_app(cx);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("data");
    std::fs::create_dir_all(&dir).unwrap();
    let config_path = dir.join("config.toml");
    let core = AppCore::with_config_path(
        Config {
            data_dir: dir.to_string_lossy().into_owned(),
            ..Default::default()
        },
        config_path.clone(),
    );
    core.create_file("existing", "pw").unwrap();
    core.create_file("local_note", "pw").unwrap();
    let (view, vcx) = mount_root(cx, core, config_path);
    draw(vcx);

    // Read existing encrypted bytes hash (note: core.create_file writes ciphertext directly on disk).
    let existing_path = dir.join("existing.safe");
    let orig_bytes = std::fs::read(&existing_path).unwrap();
    let existing_hash = sha256_hex(&orig_bytes);

    // 1. BrandNew incoming -> auto-written to disk without prompt.
    let brand_bytes = b"brand-new-safe-ciphertext".to_vec();
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.enqueue_incoming_sync(
                IncomingFile {
                    bare_name: "brand_new".to_string(),
                    bytes: brand_bytes.clone(),
                    file_hash: sha256_hex(&brand_bytes),
                    last_sent_hash: None,
                    peer_name: "手机A".to_string(),
                    from_ip: "127.0.0.1".to_string(),
                },
                cx,
            );
        });
    });
    assert_eq!(
        std::fs::read(dir.join("brand_new.safe")).unwrap(),
        brand_bytes
    );
    assert!(vcx.update(|_, cx| view.read(cx).active_sync_incoming.is_none()));
    assert!(vcx.update(|_, cx| view.read(cx).files.contains(&"brand_new".to_string())));

    // 2. Clean update -> prompts with CleanUpdate kind, does not overwrite until confirmed.
    let update_bytes = b"new-cipher-bytes-for-existing".to_vec();
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.enqueue_incoming_sync(
                IncomingFile {
                    bare_name: "existing".to_string(),
                    bytes: update_bytes.clone(),
                    file_hash: sha256_hex(&update_bytes),
                    last_sent_hash: Some(existing_hash.clone()),
                    peer_name: "手机A".to_string(),
                    from_ip: "127.0.0.1".to_string(),
                },
                cx,
            );
        });
    });
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).active_sync_incoming.as_ref().map(|i| i.kind)),
        Some(IncomingKind::CleanUpdate)
    );
    assert_eq!(
        std::fs::read(&existing_path).unwrap(),
        orig_bytes,
        "not overwritten before click"
    );
    draw(vcx);
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| this.apply_sync_overwrite_current(cx));
    });
    assert_eq!(std::fs::read(&existing_path).unwrap(), update_bytes);
    assert!(vcx.update(|_, cx| view.read(cx).active_sync_incoming.is_none()));

    // 3. Conflict -> rename to a fresh name works; rename to existing name fails safely.
    let conflict_bytes = b"conflicting-remote-bytes".to_vec();
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.enqueue_incoming_sync(
                IncomingFile {
                    bare_name: "existing".to_string(),
                    bytes: conflict_bytes.clone(),
                    file_hash: sha256_hex(&conflict_bytes),
                    last_sent_hash: Some("00".repeat(32)),
                    peer_name: "手机A".to_string(),
                    from_ip: "127.0.0.1".to_string(),
                },
                cx,
            );
        });
    });
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).active_sync_incoming.as_ref().map(|i| i.kind)),
        Some(IncomingKind::Conflict)
    );
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.sync_rename_input.update(cx, |inp, cx| {
                inp.set_value("local_note", window, cx);
            });
            assert!(
                this.apply_sync_rename_current(cx).is_err(),
                "existing target rejected"
            );
        });
    });
    assert!(
        vcx.update(|_, cx| view.read(cx).active_sync_incoming.is_some()),
        "still open on invalid rename"
    );
    draw(vcx);

    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.sync_rename_input.update(cx, |inp, cx| {
                inp.set_value("existing_renamed_copy", window, cx);
            });
            this.apply_sync_rename_current(cx).unwrap();
        });
    });
    assert_eq!(
        std::fs::read(dir.join("existing_renamed_copy.safe")).unwrap(),
        conflict_bytes
    );
    assert_eq!(std::fs::read(&existing_path).unwrap(), update_bytes);

    // 4. Conflict overwrite requires warning flag path and overwrites after confirm.
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.enqueue_incoming_sync(
                IncomingFile {
                    bare_name: "local_note".to_string(),
                    bytes: b"overwrite-me".to_vec(),
                    file_hash: sha256_hex(b"overwrite-me"),
                    last_sent_hash: None,
                    peer_name: "手机B".to_string(),
                    from_ip: "127.0.0.2".to_string(),
                },
                cx,
            );
            // Force conflict explicitly via last_sent_hash mismatch (existing file hash != None).
            this.active_sync_incoming = Some(super::SyncPendingIncoming {
                incoming: IncomingFile {
                    bare_name: "local_note".to_string(),
                    bytes: b"overwrite-me".to_vec(),
                    file_hash: sha256_hex(b"overwrite-me"),
                    last_sent_hash: None,
                    peer_name: "手机B".to_string(),
                    from_ip: "127.0.0.2".to_string(),
                },
                kind: IncomingKind::Conflict,
                existing_hash: None,
                identical: false,
            });
            this.confirm_overwrite_warning = true;
            cx.notify();
        });
    });
    draw(vcx);
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| this.apply_sync_overwrite_current(cx));
    });
    assert_eq!(
        std::fs::read(dir.join("local_note.safe")).unwrap(),
        b"overwrite-me"
    );
    assert!(!vcx.update(|_, cx| view.read(cx).confirm_overwrite_warning));

    // 5. Desktop GPUI async send to a real Rust TCP listener over loopback.
    let rx_disc = free_test_udp_port();
    let rx_cfg = SyncSettings {
        port: 0,
        discovery_port: rx_disc,
        state_path: tmp.path().join("rx_last_sent.json"),
        ..Default::default()
    };
    let receiver_engine = SyncEngine::start(rx_cfg).unwrap();
    let rx_port = receiver_engine.tcp_port();

    let expected_disk_bytes = std::fs::read(&existing_path).unwrap();
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.sync_engine = None;
            this.sync_cfg.port = 0;
            this.sync_cfg.discovery_port = free_test_udp_port();
            this.sync_cfg.state_path = tmp.path().join("tx_last_sent.json");
            // Use a fresh sender-only path with own SyncEngine on another free port.
            this.start_sync_for_test_only(cx);
        });
    });
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            let peer = PeerInfo {
                id: "peer-send".to_string(),
                name: "测试接收器".to_string(),
                ip: "127.0.0.1".to_string(),
                port: rx_port,
            };
            let key = peer.key();
            this.sync_peers = vec![peer];
            this.send_local_file_to_peer("existing", &key, cx);
        });
    });

    let mut got_bytes = None;
    for _ in 0..120 {
        vcx.run_until_parked();
        if let Some(SyncEvent::Incoming(f)) = receiver_engine.try_recv_event() {
            got_bytes = Some(f.bytes);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let st = vcx.update(|_, cx| view.read(cx).sync_status.clone());
    assert_eq!(
        got_bytes.as_deref(),
        Some(expected_disk_bytes.as_slice()),
        "status={st}"
    );
    drop(receiver_engine);
}

fn free_test_udp_port() -> u16 {
    let s = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    s.local_addr().unwrap().port()
}

#[gpui::test]
fn sync_file_menu_to_device_picker_sends_correct_files(cx: &mut TestAppContext) {
    use std::io::Read as _;
    use std::net::TcpListener;
    use std::time::{Duration, Instant};

    fn dbg(vcx: &mut VisualTestContext, sel: &str) -> gpui::Bounds<gpui::Pixels> {
        let owned = sel.to_string();
        vcx.debug_bounds(Box::leak(owned.into_boxed_str())).unwrap()
    }

    fn json_str(s: &str, key: &str) -> String {
        let pat = format!("\"{key}\":\"");
        let start = s.find(&pat).map(|i| i + pat.len()).unwrap_or(0);
        let rest = &s[start..];
        let end = rest.find('"').unwrap_or(0);
        rest[..end].to_string()
    }

    fn json_usize(s: &str, key: &str) -> usize {
        let pat = format!("\"{key}\":");
        let start = s.find(&pat).map(|i| i + pat.len()).unwrap_or(0);
        s[start..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse()
            .unwrap_or(0)
    }

    init_test_app(cx);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("data");
    std::fs::create_dir_all(&dir).unwrap();
    let config_path = dir.join("config.toml");
    let core = AppCore::with_config_path(
        Config {
            data_dir: dir.to_string_lossy().into_owned(),
            ..Default::default()
        },
        config_path.clone(),
    );
    core.create_file("book_alpha", "pw").unwrap();
    core.create_file("book_beta", "pw").unwrap();
    let expected_alpha = std::fs::read(dir.join("book_alpha.safe")).unwrap();
    let expected_beta = std::fs::read(dir.join("book_beta.safe")).unwrap();

    let l1 = TcpListener::bind("127.0.0.1:0").unwrap();
    let port1 = l1.local_addr().unwrap().port();
    let l2 = TcpListener::bind("127.0.0.1:0").unwrap();
    let port2 = l2.local_addr().unwrap().port();
    let (frame_tx, frame_rx) = std::sync::mpsc::channel::<(u32, String, Vec<u8>)>();

    for (tag, listener) in [(1u32, l1), (2u32, l2)] {
        let tx = frame_tx.clone();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut len_buf = [0u8; 4];
                if stream.read_exact(&mut len_buf).is_err() {
                    return;
                }
                let hlen = u32::from_be_bytes(len_buf) as usize;
                let mut hbuf = vec![0u8; hlen];
                if stream.read_exact(&mut hbuf).is_err() {
                    return;
                }
                let hstr = String::from_utf8(hbuf).unwrap_or_default();
                let size = json_usize(&hstr, "size");
                std::io::Write::write_all(&mut stream, &[1]).unwrap();
                let mut body = vec![0u8; size];
                if stream.read_exact(&mut body).is_err() {
                    return;
                }
                let _ = tx.send((tag, json_str(&hstr, "filename"), body));
            }
        });
    }
    drop(frame_tx);

    let (view, vcx) = mount_root(cx, core, config_path);
    draw(vcx);

    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.sync_cfg.port = 0;
            this.sync_cfg.discovery_port = free_test_udp_port();
            this.sync_cfg.state_path = tmp.path().join("tx_last.json");
            this.start_sync_for_test_only(cx);
            this.files = vec!["book_alpha".to_string(), "book_beta".to_string()];
            this.sync_peers = vec![
                safe_writing_core::sync::PeerInfo {
                    id: "ui-peer-1".to_string(),
                    name: "附近手机".to_string(),
                    ip: "127.0.0.1".to_string(),
                    port: port1,
                },
                safe_writing_core::sync::PeerInfo {
                    id: "ui-peer-2".to_string(),
                    name: "附近平板".to_string(),
                    ip: "127.0.0.1".to_string(),
                    port: port2,
                },
            ];
            cx.notify();
        });
    });
    draw(vcx);

    let bg_exec = vcx.update(|_, cx| cx.background_executor().clone());

    // Send book_beta to peer 1 via row menu -> 发送文件 -> device picker.
    let more_beta = dbg(vcx, "file-more-book_beta");
    vcx.simulate_click(more_beta.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).file_action_menu_target.clone())
            .as_deref(),
        Some("book_beta")
    );

    let send_btn = dbg(vcx, "file-action-send-btn");
    vcx.simulate_click(send_btn.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).send_device_picker_target.clone())
            .as_deref(),
        Some("book_beta")
    );

    let dev1 = dbg(vcx, "send-device-item-ui-peer-1");
    vcx.simulate_click(dev1.center(), gpui::Modifiers::default());

    let mut got1 = None;
    let dl1 = Instant::now() + Duration::from_secs(5);
    while Instant::now() < dl1 {
        vcx.run_until_parked();
        if let Ok(v) = frame_rx.try_recv() {
            got1 = Some(v);
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let (tag1, name1, bytes1) = got1.expect("peer 1 receives TCP frame");
    assert_eq!(tag1, 1);
    assert_eq!(name1, "book_beta");
    assert_eq!(bytes1, expected_beta);

    let mut st1 = String::new();
    for _ in 0..100 {
        bg_exec.advance_clock(Duration::from_millis(60));
        vcx.run_until_parked();
        st1 = vcx.update(|_, cx| view.read(cx).status.to_string());
        if st1.contains("已发送") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        st1.contains("已发送《book_beta》"),
        "toast status after beta send: {st1}"
    );
    assert!(
        vcx.update(|_, cx| view.read(cx).send_device_picker_target.clone())
            .is_none(),
        "device picker closed after sending"
    );

    // Send book_alpha to peer 2 via its own menu.
    draw(vcx);
    let more_alpha = dbg(vcx, "file-more-book_alpha");
    vcx.simulate_click(more_alpha.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    let send_btn2 = dbg(vcx, "file-action-send-btn");
    vcx.simulate_click(send_btn2.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    let dev2 = dbg(vcx, "send-device-item-ui-peer-2");
    vcx.simulate_click(dev2.center(), gpui::Modifiers::default());

    let mut got2 = None;
    let dl2 = Instant::now() + Duration::from_secs(5);
    while Instant::now() < dl2 {
        vcx.run_until_parked();
        if let Ok(v) = frame_rx.try_recv() {
            got2 = Some(v);
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let (tag2, name2, bytes2) = got2.expect("peer 2 receives TCP frame");
    assert_eq!(tag2, 2);
    assert_eq!(name2, "book_alpha");
    assert_eq!(bytes2, expected_alpha);

    // Sync settings overlay: random nickname button fills name input with word-pool nickname.
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.sync_overlay_open = true;
            cx.notify();
        });
    });
    draw(vcx);
    let rand_btn = dbg(vcx, "sync-random-name-btn");
    vcx.simulate_click(rand_btn.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    let name_val = vcx.update(|_, cx| view.read(cx).sync_name_input.read(cx).value().to_string());
    assert!(
        name_val.contains('的'),
        "random nickname filled into input: {name_val}"
    );
}

#[gpui::test]
fn receive_confirm_toggle_and_request_dialog(cx: &mut TestAppContext) {
    init_test_app(cx);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let (core, config_path) = make_core_in_dir(&dir);
    let (view, vcx) = mount_root(cx, core, config_path.clone());
    draw(vcx);

    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.sync_overlay_open = true;
            cx.notify();
        });
    });
    draw(vcx);
    let tgl = vcx.debug_bounds("sync-confirm-receive-btn").unwrap();
    vcx.simulate_click(tgl.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    let enabled = vcx.update(|_, cx| view.read(cx).sync_cfg.confirm_receive);
    assert!(enabled);
    let settings_dir = config_path.parent().unwrap().to_path_buf();
    let (loaded, _) = safe_writing_core::sync::load_sync_settings_file(
        &settings_dir.join("sync_settings.json"),
        settings_dir.join("sync_last_sent.json"),
    );
    assert!(loaded.confirm_receive, "confirm_receive persisted to disk");
    assert!(vcx.debug_bounds("sync-confirm-receive-btn").is_some());

    // Enqueue a receive request and approve it via the dialog button.
    let (tx1, rx1) = std::sync::mpsc::channel::<bool>();
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.receive_requests
                .push_back(safe_writing_core::sync::ReceiveRequestEvent {
                    id: 101,
                    bare_name: "外部来稿".to_string(),
                    size: 4096,
                    file_hash: "abc".to_string(),
                    last_sent_hash: None,
                    peer_name: "晨曦的书桌".to_string(),
                    from_ip: "192.168.0.50".to_string(),
                    reply_tx: tx1,
                });
            cx.notify();
        });
    });
    draw(vcx);
    assert!(vcx.debug_bounds("receive-request-backdrop").is_some());
    let accept_b = vcx.debug_bounds("receive-accept-btn").unwrap();
    vcx.simulate_click(accept_b.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    assert_eq!(rx1.try_recv(), Ok(true));
    assert!(vcx.debug_bounds("receive-accept-btn").is_none());

    // Reject path sends false and closes dialog.
    let (tx2, rx2) = std::sync::mpsc::channel::<bool>();
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.receive_requests
                .push_back(safe_writing_core::sync::ReceiveRequestEvent {
                    id: 102,
                    bare_name: "另一份稿件".to_string(),
                    size: 128,
                    file_hash: "def".to_string(),
                    last_sent_hash: None,
                    peer_name: "晚风".to_string(),
                    from_ip: "192.168.0.51".to_string(),
                    reply_tx: tx2,
                });
            cx.notify();
        });
    });
    draw(vcx);
    let reject_b = vcx.debug_bounds("receive-reject-btn").unwrap();
    vcx.simulate_click(reject_b.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    assert_eq!(rx2.try_recv(), Ok(false));
    assert!(vcx.debug_bounds("receive-request-backdrop").is_none());
}

#[gpui::test]
fn save_and_lock_shortcuts_use_platform_modifier(cx: &mut TestAppContext) {
    init_test_app(cx);
    cx.update(crate::bind_app_shortcuts);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let (core, config_path) = make_session_core(&dir, true);
    let (view, vcx) = mount_root(cx, core, config_path);
    draw(vcx);

    type_chinese(&view, vcx, "快捷键保存标记");
    assert!(vcx.update(|_, cx| view.read(cx).is_dirty(cx)));

    let save_key = if cfg!(target_os = "macos") {
        "cmd-s"
    } else {
        "ctrl-s"
    };
    vcx.simulate_keystrokes(save_key);
    vcx.run_until_parked();
    draw(vcx);
    assert!(
        !vcx.update(|_, cx| view.read(cx).is_dirty(cx)),
        "{save_key} should save dirty session"
    );

    type_chinese(&view, vcx, "再改一点");
    assert!(vcx.update(|_, cx| view.read(cx).is_dirty(cx)));
    let lock_key = if cfg!(target_os = "macos") {
        "cmd-l"
    } else {
        "ctrl-l"
    };
    vcx.simulate_keystrokes(lock_key);
    vcx.run_until_parked();
    draw(vcx);
    assert!(
        !vcx.update(|_, cx| view.read(cx).has_session(cx)),
        "{lock_key} should save and lock file"
    );
}

#[gpui::test]
fn passage_menu_pops_down_at_top_and_up_at_bottom(cx: &mut TestAppContext) {
    init_test_app(cx);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let (core, config_path) = make_session_core(&dir, true);
    let (view, vcx) = mount_root(cx, core, config_path);
    draw(vcx);

    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            for i in 1..35 {
                this.create_passage(&format!("测试章节{i}"), cx).unwrap();
            }
        });
    });
    draw(vcx);

    // Top row: menu drops down below the button.
    let top_btn_sel: &'static str = "passage-more-0";
    let top_btn = vcx
        .debug_bounds(top_btn_sel)
        .expect("top more button visible");
    vcx.simulate_click(top_btn.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    let menu_top = vcx
        .debug_bounds("passage-menu-popup")
        .expect("menu open at top");
    assert!(
        menu_top.origin.y.as_f32() > top_btn.origin.y.as_f32(),
        "top row menu should appear below button: menu={menu_top:?} btn={top_btn:?}"
    );
    assert!(!vcx.update(|_, cx| view.read(cx).passage_menu_open_up));

    // Close it and scroll passage list to the very bottom.
    vcx.simulate_click(top_btn.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    let scroll = vcx.update(|_, cx| view.read(cx).passage_scroll.clone());
    scroll.scroll_to_bottom();
    draw(vcx);

    let mut last_visible: Option<(usize, gpui::Bounds<gpui::Pixels>)> = None;
    for i in 0..35 {
        let sel: &'static str = Box::leak(format!("passage-more-{i}").into_boxed_str());
        if let Some(b) = vcx.debug_bounds(sel)
            && last_visible
                .as_ref()
                .map(|(_, prev)| b.origin.y > prev.origin.y)
                .unwrap_or(true)
        {
            last_visible = Some((i, b));
        }
    }
    let (bottom_idx, bottom_btn) = last_visible.expect("at least one row visible after scrolling");

    vcx.simulate_click(bottom_btn.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    let menu_bottom = vcx
        .debug_bounds("passage-menu-popup")
        .expect("menu open at bottom");
    assert!(
        vcx.update(|_, cx| view.read(cx).passage_menu_open_up),
        "bottom row {bottom_idx} should open menu upward"
    );
    assert!(
        menu_bottom.origin.y.as_f32() < bottom_btn.origin.y.as_f32(),
        "bottom row menu should appear above button: menu={menu_bottom:?} btn={bottom_btn:?}"
    );

    // Menu item is clickable (not occluded/clipped by scroll container).
    let del_sel: &'static str = Box::leak(format!("passage-del-{bottom_idx}").into_boxed_str());
    let del_b = vcx.debug_bounds(del_sel).expect("delete item bounds");
    vcx.simulate_click(del_b.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).passage_menu_open),
        None,
        "clicking Delete item in bottom popup should activate and close menu"
    );
}

fn set_import_password_field(
    view: &Entity<SafeWritingView>,
    vcx: &mut VisualTestContext,
    value: &str,
) {
    vcx.update(|window, cx| {
        let input = view.read(cx).import_password_input.clone();
        input.update(cx, |inp, cx| inp.set_value(value, window, cx));
    });
    vcx.run_until_parked();
}

#[gpui::test]
fn import_passages_from_other_safe_file_full_flow(cx: &mut TestAppContext) {
    init_test_app(cx);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    std::fs::create_dir_all(&dir).unwrap();
    let config_path = dir.join("config.toml");
    let core = AppCore::with_config_path(
        Config {
            data_dir: dir.to_string_lossy().into_owned(),
            ..Default::default()
        },
        config_path.clone(),
    );

    let img_bytes = b"IMPORTED-PNG-IMAGE-BYTES".to_vec();
    let img_digest = safe_writing_core::state::sha256_hex(&img_bytes);
    let src_pt = safe_writing_core::data_structures::PlainText::from_passages_images(
        vec![
            safe_writing_core::data_structures::Passage::new(0, "源一".into(), "源一正文".into()),
            safe_writing_core::data_structures::Passage::new(
                1,
                "源二带图".into(),
                format!("源二正文 ![img]({img_digest})"),
            ),
            safe_writing_core::data_structures::Passage::new(2, "源三".into(), "源三正文".into()),
        ],
        vec![img_bytes.clone()],
    );
    let src_safe_path = dir.join("源文章.safe");
    let src_file_bytes = src_pt.encrypt("src-pw");
    std::fs::write(&src_safe_path, &src_file_bytes).unwrap();

    let chat_pt = safe_writing_core::data_structures::PlainText::new_chat(1, vec![]);
    std::fs::write(dir.join("聊天源.safe"), chat_pt.encrypt("chat-pw")).unwrap();

    let target_pt = safe_writing_core::data_structures::PlainText::from_passages(
        ["目标A", "目标B", "目标C"]
            .iter()
            .enumerate()
            .map(|(i, t)| {
                safe_writing_core::data_structures::Passage::new(
                    i,
                    (*t).to_string(),
                    format!("{t}内容"),
                )
            })
            .collect(),
    );
    std::fs::write(dir.join("目标文件.safe"), target_pt.encrypt("cur-pw")).unwrap();

    let mut core = core;
    core.open_and_decrypt("目标文件", "cur-pw").unwrap();
    core.set_current_passage(1).unwrap();

    let (view, vcx) = mount_root(cx, core, config_path);
    draw(vcx);
    assert_eq!(
        vcx.update(|_, cx| view
            .read(cx)
            .core
            .read(cx)
            .get_current_passage_index()
            .unwrap()),
        1
    );

    // Button in passage list header opens modal; candidates exclude current file.
    let import_btn = vcx
        .debug_bounds("passage-import-btn")
        .expect("import button in passage list header");
    vcx.simulate_click(import_btn.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    assert!(vcx.debug_bounds("import-passages-backdrop").is_some());
    let (cands, cur_file) = vcx.update(|_, cx| {
        let this = view.read(cx);
        (
            this.import_candidates.clone(),
            this.core.read(cx).get_current_file().unwrap(),
        )
    });
    assert_eq!(cur_file, "目标文件");
    assert_eq!(cands.len(), 2, "two other files only: {cands:?}");
    assert!(!cands.contains(&"目标文件".to_string()));

    let chat_idx = cands.iter().position(|f| f == "聊天源").unwrap();
    let src_idx = cands.iter().position(|f| f == "源文章").unwrap();

    // 1) Chat-mode source is rejected with a message after password check.
    let chat_sel: &'static str = Box::leak(format!("import-file-item-{chat_idx}").into_boxed_str());
    let chat_row = vcx.debug_bounds(chat_sel).unwrap();
    vcx.simulate_click(chat_row.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    assert!(vcx.debug_bounds("import-password-field").is_some());
    set_import_password_field(&view, vcx, "chat-pw");
    let pw_ok = vcx.debug_bounds("import-password-submit-btn").unwrap();
    vcx.simulate_click(pw_ok.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    assert!(vcx.debug_bounds("import-error-text").is_some());
    assert!(
        vcx.update(|_, cx| view.read(cx).import_error.clone())
            .unwrap()
            .contains("文章")
    );

    // Back to file list, choose article source.
    let back_b = vcx.debug_bounds("import-back-btn").unwrap();
    vcx.simulate_click(back_b.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);

    let src_sel: &'static str = Box::leak(format!("import-file-item-{src_idx}").into_boxed_str());
    let src_row = vcx.debug_bounds(src_sel).unwrap();
    vcx.simulate_click(src_row.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);

    // 2) Wrong password via Enter key shows error and leaves current session/editor untouched.
    set_import_password_field(&view, vcx, "wrong-pw");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    draw(vcx);
    assert!(vcx.debug_bounds("import-error-text").is_some());
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).import_error.clone())
            .as_deref(),
        Some("密码错误，请重试")
    );
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).core.read(cx).get_current_file().unwrap()),
        "目标文件"
    );
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).editor.read(cx).source()),
        "目标B内容"
    );

    // 3) Correct password -> passage checkbox list with default select-all.
    set_import_password_field(&view, vcx, "src-pw");
    let pw_ok2 = vcx.debug_bounds("import-password-submit-btn").unwrap();
    vcx.simulate_click(pw_ok2.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    assert!(vcx.debug_bounds("import-passage-item-0").is_some());
    assert!(vcx.debug_bounds("import-passage-item-2").is_some());
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).import_selected.clone()),
        vec![true, true, true]
    );

    // Select none -> confirm does nothing; then select all -> toggle item 2 off.
    let none_b = vcx.debug_bounds("import-select-none-btn").unwrap();
    vcx.simulate_click(none_b.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).import_selected.clone()),
        vec![false, false, false]
    );
    let confirm_none = vcx.debug_bounds("import-confirm-btn").unwrap();
    vcx.simulate_click(confirm_none.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    assert!(vcx.debug_bounds("import-passages-backdrop").is_some());
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).core.read(cx).get_passages().unwrap().len()),
        3
    );

    let all_b = vcx.debug_bounds("import-select-all-btn").unwrap();
    vcx.simulate_click(all_b.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    let item2 = vcx.debug_bounds("import-passage-item-2").unwrap();
    vcx.simulate_click(item2.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).import_selected.clone()),
        vec![true, true, false]
    );

    // Confirm import -> inserted after current chapter (index 1), with referenced image copied.
    let confirm_b = vcx.debug_bounds("import-confirm-btn").unwrap();
    vcx.simulate_click(confirm_b.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    assert!(vcx.debug_bounds("import-passages-backdrop").is_none());
    let titles: Vec<String> = vcx.update(|_, cx| {
        view.read(cx)
            .core
            .read(cx)
            .get_passages()
            .unwrap()
            .into_iter()
            .map(|p| p.title)
            .collect()
    });
    assert_eq!(titles, vec!["目标A", "目标B", "源一", "源二带图", "目标C"]);
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).passage_index),
        1,
        "current passage index unchanged"
    );
    assert_eq!(
        vcx.update(|_, cx| view.read(cx).editor.read(cx).source()),
        "目标B内容"
    );
    assert!(vcx.update(|_, cx| view.read(cx).is_dirty(cx)));

    // Save to disk and verify persistence with original password and source file untouched.
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| this.save(cx).unwrap());
    });
    let saved_ct = std::fs::read_to_string(dir.join("目标文件.safe")).unwrap();
    let decrypted =
        safe_writing_core::data_structures::PlainText::decrypt("cur-pw", &saved_ct).unwrap();
    assert_eq!(decrypted.passages().len(), 5);
    assert_eq!(decrypted.images().len(), 1);
    assert_eq!(decrypted.images()[0], img_bytes);
    assert_eq!(
        std::fs::read_to_string(&src_safe_path).unwrap(),
        src_file_bytes,
        "source .safe file unchanged"
    );
}

#[gpui::test]
fn import_modal_rejects_chat_session(cx: &mut TestAppContext) {
    init_test_app(cx);
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path().to_path_buf();
    let mut c_chat = AppCore::with_config_path(
        Config {
            data_dir: d.to_string_lossy().into_owned(),
            ..Default::default()
        },
        d.join("config.toml"),
    );
    c_chat
        .create_file_with_mode("对话文件", "pw", FileMode::Chat)
        .unwrap();
    c_chat.open_and_decrypt("对话文件", "pw").unwrap();
    let (v_chat, vcx_chat) = mount_root(cx, c_chat, d.join("config.toml"));
    draw(vcx_chat);
    assert!(vcx_chat.debug_bounds("passage-import-btn").is_none());
    vcx_chat.update(|window, cx| {
        v_chat.update(cx, |this, cx| this.open_import_passages_modal(window, cx));
    });
    assert!(!vcx_chat.update(|_, cx| v_chat.read(cx).import_passages_open));
}

#[gpui::test]
fn import_modal_non_three_line_file_shows_format_error_not_password_error(cx: &mut TestAppContext) {
    init_test_app(cx);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    std::fs::create_dir_all(&dir).unwrap();
    let config_path = dir.join("config.toml");
    let mut core = AppCore::with_config_path(
        Config {
            data_dir: dir.to_string_lossy().into_owned(),
            ..Default::default()
        },
        config_path.clone(),
    );
    let target_pt = safe_writing_core::data_structures::PlainText::from_passages(vec![
        safe_writing_core::data_structures::Passage::new(0, "第一章".into(), "正文".into()),
    ]);
    std::fs::write(dir.join("当前.safe"), target_pt.encrypt("pw")).unwrap();
    std::fs::write(dir.join("非三行文件.safe"), b"single-line-data").unwrap();
    core.open_and_decrypt("当前", "pw").unwrap();

    let (view, vcx) = mount_root(cx, core, config_path);
    draw(vcx);
    vcx.update(|window, cx| {
        view.update(cx, |this, cx| this.open_import_passages_modal(window, cx));
    });
    vcx.run_until_parked();
    draw(vcx);
    let bad_idx = vcx.update(|_, cx| {
        view.read(cx)
            .import_candidates
            .iter()
            .position(|f| f == "非三行文件")
            .unwrap()
    });
    let bad_sel: &'static str = Box::leak(format!("import-file-item-{bad_idx}").into_boxed_str());
    let bad_row = vcx.debug_bounds(bad_sel).unwrap();
    vcx.simulate_click(bad_row.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    set_import_password_field(&view, vcx, "任意密码");
    let pw_ok = vcx.debug_bounds("import-password-submit-btn").unwrap();
    vcx.simulate_click(pw_ok.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    let msg = vcx
        .update(|_, cx| view.read(cx).import_error.clone())
        .unwrap();
    assert!(msg.contains("文件格式无效"), "unexpected message: {msg}");
    assert!(!msg.contains("密码错误"));
}

#[test]
fn import_decrypt_error_messages_distinguish_password_format_and_inner_codec() {
    use safe_writing_core::Error;
    let dec_err = crate::import_decrypt_error_message(&Error::DecryptionFail);
    assert!(dec_err.contains("文件格式无效") && !dec_err.contains("密码错误"));
    let inner_err = crate::import_decrypt_error_message(&Error::InvalidUTF8);
    assert!(inner_err.contains("密码校验已通过") && !inner_err.contains("Invalid UTF-8"));
}

#[gpui::test]
fn import_modal_wheel_scrolls_modal_list_not_background_editor(cx: &mut TestAppContext) {
    init_test_app(cx);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    std::fs::create_dir_all(&dir).unwrap();
    let config_path = dir.join("config.toml");
    let mut core = AppCore::with_config_path(
        Config {
            data_dir: dir.to_string_lossy().into_owned(),
            ..Default::default()
        },
        config_path.clone(),
    );

    let long_md = (0..120)
        .map(|i| format!("背景正文第{i}行段落，用于让编辑器具有足够滚动高度。\n"))
        .collect::<Vec<_>>()
        .join("\n");
    let target_pt = safe_writing_core::data_structures::PlainText::from_passages(vec![
        safe_writing_core::data_structures::Passage::new(0, "长文章".into(), long_md),
    ]);
    std::fs::write(dir.join("当前.safe"), target_pt.encrypt("pw")).unwrap();

    let many_passages: Vec<_> = (0..40)
        .map(|i| {
            safe_writing_core::data_structures::Passage::new(
                i,
                format!("源章节{i}"),
                format!("内容{i}"),
            )
        })
        .collect();
    let src_pt = safe_writing_core::data_structures::PlainText::from_passages(many_passages);
    std::fs::write(dir.join("源文件.safe"), src_pt.encrypt("src-pw")).unwrap();

    core.open_and_decrypt("当前", "pw").unwrap();
    let (view, vcx) = mount_root(cx, core, config_path);
    draw(vcx);

    vcx.update(|window, cx| {
        view.update(cx, |this, cx| this.open_import_passages_modal(window, cx));
    });
    vcx.run_until_parked();
    draw(vcx);

    // Choose 源文件 and enter correct password through UI to reach passage selection.
    let src_idx = vcx.update(|_, cx| {
        view.read(cx)
            .import_candidates
            .iter()
            .position(|f| f == "源文件")
            .unwrap()
    });
    let sel: &'static str = Box::leak(format!("import-file-item-{src_idx}").into_boxed_str());
    let row_b = vcx.debug_bounds(sel).unwrap();
    vcx.simulate_click(row_b.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);
    set_import_password_field(&view, vcx, "src-pw");
    let ok_b = vcx.debug_bounds("import-password-submit-btn").unwrap();
    vcx.simulate_click(ok_b.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    draw(vcx);

    // Also give background editor scroll some room and non-zero starting offset.
    let bg_max = vcx.update(|_, cx| view.read(cx).scroll.max_offset().y.as_f32());
    assert!(bg_max > 100.0, "background editor scrollable: max={bg_max}");
    let bg_scroll = vcx.update(|_, cx| view.read(cx).scroll.clone());
    bg_scroll.set_offset(gpui::point(gpui::px(0.), gpui::px(60.)));
    draw(vcx);
    let bg_before = bg_scroll.offset().y.as_f32();

    let list_b = vcx
        .debug_bounds("import-passage-list")
        .expect("passage list visible");
    let list_offset_before =
        vcx.update(|_, cx| view.read(cx).import_list_scroll.offset().y.as_f32());

    vcx.simulate_event(gpui::ScrollEvent {
        position: list_b.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-180.))),
        ..Default::default()
    });
    draw(vcx);
    let list_offset_after =
        vcx.update(|_, cx| view.read(cx).import_list_scroll.offset().y.as_f32());
    let bg_after = bg_scroll.offset().y.as_f32();
    assert_ne!(
        list_offset_after, list_offset_before,
        "modal list itself should scroll"
    );
    assert_eq!(
        bg_after, bg_before,
        "background editor must NOT scroll behind modal"
    );
}

#[test]
fn linux_desktop_entry_installs_icon_and_preserves_mtime() {
    let tmp = tempfile::tempdir().unwrap();
    let exec = tmp.path().join("bin dir/safe-writing-$test");
    let (desktop_path, changed_first) =
        crate::install_linux_desktop_entry(tmp.path(), &exec).unwrap();
    assert!(changed_first);
    assert!(desktop_path.ends_with("applications/safe-writing.desktop"));

    let content = std::fs::read_to_string(&desktop_path).unwrap();
    assert!(content.contains("StartupWMClass=safe-writing\n"));
    assert!(!content.contains(r#"Exec="/tmp/""#));
    let expected_exec = crate::desktop_exec_arg(&exec);
    assert!(expected_exec.starts_with('"') && expected_exec.ends_with('"'));
    assert!(expected_exec.contains(r"\$test"));
    assert!(content.contains(&format!("Exec={expected_exec}\n")));

    let icon_path = tmp
        .path()
        .join("icons/hicolor/512x512/apps/safe-writing.png");
    let expected_icon: &[u8] = include_bytes!("../assets/icon.png");
    assert_eq!(std::fs::read(&icon_path).unwrap(), expected_icon);

    let mtime1 = std::fs::metadata(&desktop_path)
        .unwrap()
        .modified()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    let (_, changed_second) = crate::install_linux_desktop_entry(tmp.path(), &exec).unwrap();
    assert!(!changed_second);
    let mtime2 = std::fs::metadata(&desktop_path)
        .unwrap()
        .modified()
        .unwrap();
    assert_eq!(mtime1, mtime2);
}

#[gpui::test]
fn drag_reorder_shows_target_indicator_and_drops_at_indicated_slot(cx: &mut TestAppContext) {
    init_test_app(cx);
    let tmp = tempfile::tempdir().unwrap();
    let (core, config_path) = make_session_core(tmp.path(), false);
    let (view, vcx) = mount_root(cx, core, config_path);
    draw(vcx);

    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.create_passage("章B", cx).unwrap();
            this.create_passage("章C", cx).unwrap();
            this.create_passage("章D", cx).unwrap();
            this.create_passage("章E", cx).unwrap();
        });
    });
    draw(vcx);

    let orig_titles: Vec<String> = vcx.update(|_, cx| {
        view.read(cx)
            .core
            .read(cx)
            .get_passages()
            .unwrap()
            .into_iter()
            .map(|p| p.title)
            .collect()
    });
    assert_eq!(orig_titles.len(), 5);

    let move_drag = |vcx: &mut VisualTestContext, pos: gpui::Point<gpui::Pixels>| {
        vcx.simulate_mouse_move(pos, gpui::MouseButton::Left, Default::default());
        vcx.simulate_mouse_move(
            gpui::point(pos.x + gpui::px(0.5), pos.y),
            gpui::MouseButton::Left,
            Default::default(),
        );
    };
    let row_bounds = |vcx: &mut VisualTestContext, i: usize| -> gpui::Bounds<gpui::Pixels> {
        let key: &'static str = Box::leak(format!("passage-row-{i}").into_boxed_str());
        vcx.debug_bounds(key).unwrap()
    };

    // 1) Drag row 0 to lower half of row 2 (insertion slot 3 -> before original row 3).
    let r0 = row_bounds(vcx, 0);
    let r2 = row_bounds(vcx, 2);
    let start = gpui::point(
        r0.origin.x + gpui::px(40.),
        r0.origin.y + r0.size.height / 2.,
    );
    let target_lower = gpui::point(
        r2.origin.x + gpui::px(40.),
        r2.origin.y + r2.size.height * 0.75,
    );
    vcx.simulate_mouse_down(start, gpui::MouseButton::Left, Default::default());
    move_drag(vcx, target_lower);
    draw(vcx);

    vcx.update(|_, cx| {
        assert!(cx.has_active_drag(), "drag should be active while moving");
        assert_eq!(view.read(cx).drag_insert_slot, Some(3));
    });
    let bar = vcx
        .debug_bounds("passage-drop-indicator")
        .expect("insertion line visible during drag");
    let r2_bottom = r2.origin.y + r2.size.height;
    assert!(
        (bar.origin.y.as_f32() - r2_bottom.as_f32()).abs() < 5.0,
        "indicator line sits at bottom edge of row 2: bar.y={:?} row2.bottom={:?}",
        bar.origin.y,
        r2_bottom
    );

    // 2) Move to upper half of row 2 -> insertion slot 2 (top edge of row 2), drop there.
    let target_upper = gpui::point(
        r2.origin.x + gpui::px(40.),
        r2.origin.y + r2.size.height * 0.25,
    );
    move_drag(vcx, target_upper);
    draw(vcx);
    vcx.update(|_, cx| assert_eq!(view.read(cx).drag_insert_slot, Some(2)));
    let bar2 = vcx
        .debug_bounds("passage-drop-indicator")
        .expect("insertion line still visible");
    assert!(
        (bar2.origin.y.as_f32() - r2.origin.y.as_f32()).abs() < 5.0,
        "indicator line moves to top edge of row 2"
    );

    vcx.simulate_mouse_up(target_upper, gpui::MouseButton::Left, Default::default());
    draw(vcx);

    let after_titles: Vec<String> = vcx.update(|_, cx| {
        assert!(!cx.has_active_drag());
        assert_eq!(view.read(cx).drag_insert_slot, None);
        view.read(cx)
            .core
            .read(cx)
            .get_passages()
            .unwrap()
            .into_iter()
            .map(|p| p.title)
            .collect()
    });
    assert_eq!(
        after_titles,
        vec![
            orig_titles[1].clone(),
            orig_titles[0].clone(),
            orig_titles[2].clone(),
            orig_titles[3].clone(),
            orig_titles[4].clone(),
        ]
    );
    assert!(vcx.debug_bounds("passage-drop-indicator").is_none());

    // 3) Drag current row 0 below last row -> moves to very end.
    draw(vcx);
    let r0b = row_bounds(vcx, 0);
    let r4 = row_bounds(vcx, 4);
    let start_b = gpui::point(
        r0b.origin.x + gpui::px(40.),
        r0b.origin.y + r0b.size.height / 2.,
    );
    let target_bottom = gpui::point(
        r4.origin.x + gpui::px(40.),
        r4.origin.y + r4.size.height * 0.85,
    );
    vcx.simulate_mouse_down(start_b, gpui::MouseButton::Left, Default::default());
    move_drag(vcx, target_bottom);
    draw(vcx);
    vcx.update(|_, cx| assert_eq!(view.read(cx).drag_insert_slot, Some(5)));
    let bar3 = vcx
        .debug_bounds("passage-drop-indicator")
        .expect("bottom insertion line visible");
    let r4_bottom = r4.origin.y + r4.size.height;
    assert!((bar3.origin.y.as_f32() - r4_bottom.as_f32()).abs() < 5.0);
    vcx.simulate_mouse_up(target_bottom, gpui::MouseButton::Left, Default::default());
    draw(vcx);
    let end_titles: Vec<String> = vcx.update(|_, cx| {
        view.read(cx)
            .core
            .read(cx)
            .get_passages()
            .unwrap()
            .into_iter()
            .map(|p| p.title)
            .collect()
    });
    assert_eq!(
        end_titles,
        vec![
            after_titles[1].clone(),
            after_titles[2].clone(),
            after_titles[3].clone(),
            after_titles[4].clone(),
            after_titles[0].clone(),
        ]
    );

    // 4) Cancel drag by releasing outside list -> order unchanged, indicator cleared.
    let r0c = row_bounds(vcx, 0);
    let r2c = row_bounds(vcx, 2);
    let start_c = gpui::point(
        r0c.origin.x + gpui::px(40.),
        r0c.origin.y + r0c.size.height / 2.,
    );
    let hover_c = gpui::point(
        r2c.origin.x + gpui::px(40.),
        r2c.origin.y + r2c.size.height / 2.,
    );
    vcx.simulate_mouse_down(start_c, gpui::MouseButton::Left, Default::default());
    move_drag(vcx, hover_c);
    draw(vcx);
    assert!(vcx.debug_bounds("passage-drop-indicator").is_some());
    let outside = gpui::point(gpui::px(700.), gpui::px(420.));
    vcx.simulate_mouse_move(outside, gpui::MouseButton::Left, Default::default());
    vcx.simulate_mouse_up(outside, gpui::MouseButton::Left, Default::default());
    draw(vcx);
    let cancelled_titles: Vec<String> = vcx.update(|_, cx| {
        assert!(!cx.has_active_drag());
        assert_eq!(view.read(cx).drag_insert_slot, None);
        view.read(cx)
            .core
            .read(cx)
            .get_passages()
            .unwrap()
            .into_iter()
            .map(|p| p.title)
            .collect()
    });
    assert_eq!(cancelled_titles, end_titles);
    assert!(vcx.debug_bounds("passage-drop-indicator").is_none());
}

#[gpui::test]
fn editor_title_input_has_enough_height_and_line_height_to_avoid_top_clipping(
    cx: &mut TestAppContext,
) {
    init_test_app(cx);
    let tmp = tempfile::tempdir().unwrap();
    let (core, config_path) = make_session_core(tmp.path(), false);
    let (view, vcx) = mount_root(cx, core, config_path);
    draw(vcx);
    draw(vcx);

    let (input_bounds, text_bounds, line_height) = vcx.update(|_, cx| {
        let state = view.read(cx).title_input.read(cx);
        (
            state.input_bounds(),
            state.text_bounds(),
            state.line_height(),
        )
    });
    let lh = line_height.expect("title text laid out");
    assert!(
        lh >= gpui::px(38.),
        "title line height should be ~40px instead of 20px, got {:?}",
        lh
    );
    let tb = text_bounds.expect("title text bounds available");
    assert!(
        tb.origin.y >= input_bounds.origin.y - gpui::px(0.5)
            && tb.bottom() <= input_bounds.bottom() + gpui::px(0.5),
        "laid-out title text must sit inside title input bounds without top clipping: text={:?} input={:?}",
        tb,
        input_bounds
    );
}
