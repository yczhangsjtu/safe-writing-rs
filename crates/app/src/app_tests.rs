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
use safe_writing_core::{AppCore, config::Config};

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
fn passage_crud_switch_move_and_special_protection(cx: &mut TestAppContext) {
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
            let mut settings = this.core.read(cx).load_ai_settings().unwrap_or_default();
            settings.background = "测试背景设定".to_string();
            this.core.update(cx, |core, _cx| {
                core.save_ai_settings(settings).unwrap();
            });
            let passages = this.core.read(cx).get_passages().unwrap();
            let ai_idx = passages.iter().position(|p| p.title == ".ai").unwrap();
            this.delete_passage_now(ai_idx, cx);
            let after = this.core.read(cx).get_passages().unwrap();
            assert!(after.iter().any(|p| p.title == ".ai"));
        });
    });

    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.switch_passage(0, cx).unwrap();
            this.delete_passage_now(0, cx);
            let passages = this.core.read(cx).get_passages().unwrap();
            let cur_title = &passages[this.passage_index].title;
            assert_ne!(cur_title, ".ai");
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

    vcx.update(|_, cx| {
        view.update(cx, |this, cx| this.open_ai_settings_view(cx));
    });
    draw(vcx);
    assert!(vcx.update(|_, cx| {
        let v = view.read(cx);
        !v.gallery_visible
            && v.core
                .read(cx)
                .get_passages()
                .unwrap()
                .get(v.passage_index)
                .map(|p| p.title == ".ai")
                .unwrap_or(false)
            && v.ai_settings_view.is_some()
    }));
    vcx.update(|_, cx| {
        view.update(cx, |this, cx| {
            this.switch_passage(0, cx).unwrap();
        });
    });
    draw(vcx);

    vcx.update(|window, cx| {
        view.update(cx, |this, cx| {
            this.apply_link_edit(LinkEditAction::Remove, window, cx);
        })
    });
}

#[gpui::test]
fn dirty_close_guard_theme_toggle_and_side_panels(cx: &mut TestAppContext) {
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

    // Toggle right side panels and render frames without panic.
    vcx.update(|_, cx| view.update(cx, |this, cx| this.toggle_copilot(cx)));
    draw(vcx);
    vcx.update(|_, cx| view.update(cx, |this, cx| this.toggle_workspace(cx)));
    draw(vcx);
    assert!(vcx.update(|_, cx| view.read(cx).show_workspace));
    vcx.update(|_, cx| view.update(cx, |this, cx| this.toggle_session(cx)));
    draw(vcx);
    assert!(vcx.update(|_, cx| {
        let v = view.read(cx);
        v.show_session && !v.show_workspace
    }));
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
