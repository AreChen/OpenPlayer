use super::*;
use anyhow::{Result, ensure};
use gpui::{AsyncApp, ClipboardItem, EntityInputHandler, Keystroke, WindowHandle};
use std::time::Duration;

pub(in crate::player::player_view) async fn exercise(
    window: WindowHandle<PlayerView>,
    cx: &mut AsyncApp,
) -> Result<()> {
    let main = window.update(cx, |v, w, cx| {
        v.send("openNetworkStream", Value::Null, cx);
        w.window_handle()
    })?;
    let key = |cx: &mut AsyncApp, name: &'static str| {
        main.update(cx, |_, w, cx| {
            w.dispatch_keystroke(Keystroke::parse(name).unwrap(), cx)
        })
    };
    let settle = |cx: &AsyncApp| cx.background_executor().timer(Duration::from_millis(160));
    settle(cx).await;
    let hwnd = window.update(cx, |v, w, cx| {
        ensure!(
            v.fields.stream.read(cx).is_focused(w),
            "No initial stream focus"
        );
        crate::player::hwnd(w)
    })??;
    super::super::quick_open::address::type_keys(hwnd, cx, "abc").await?;
    key(cx, "ctrl-a")?;
    window.update(cx, |v, w, cx| {
        v.fields.stream.update(cx, |i, cx| {
            ensure!(
                i.text().eq_ignore_ascii_case("abc"),
                "Ctrl+A erased the text"
            );
            ensure!(i.selected_text_range(false, w, cx).unwrap().range == (0..3));
            Ok::<_, anyhow::Error>(())
        })
    })??;
    key(cx, "home")?;
    key(cx, "right")?;
    key(cx, "delete")?;
    key(cx, "ctrl-z")?;
    window.update(cx, |v, _, cx| {
        ensure!(v.fields.stream.read(cx).text().eq_ignore_ascii_case("abc"));
        Ok::<_, anyhow::Error>(())
    })??;
    key(cx, "ctrl-y")?;
    window.update(cx, |v, w, cx| {
        v.fields.stream.update(cx, |i, cx| {
            ensure!(
                i.text().eq_ignore_ascii_case("ac"),
                "Delete did not edit in place"
            );
            i.replace_and_mark_text_in_range(None, "拼", Some(1..1), w, cx);
            ensure!(i.unmarked_text().is_none());
            Ok::<_, anyhow::Error>(())
        })
    })??;
    key(cx, "enter")?;
    window.update(cx, |v, w, cx| {
        ensure!(
            v.ui.stream.as_ref().is_some_and(|s| s.error.is_none()),
            "IME committed the form"
        );
        v.fields.stream.update(cx, |i, cx| {
            i.replace_text_in_range(None, "中", w, cx);
            ensure!(i.text().eq_ignore_ascii_case("a中c"));
            i.paste(ClipboardItem::new_string("line1\nline2".into()), w, cx);
            ensure!(i.unmarked_text().is_none() && i.text().eq_ignore_ascii_case("a中c"));
            Ok::<_, anyhow::Error>(())
        })
    })??;
    key(cx, "ctrl-a")?;
    key(cx, "enter")?;
    window.update(cx, |v, _, cx| {
        ensure!(
            v.ui.stream.as_ref().is_some_and(|s| s.error.is_some()),
            "Invalid URL succeeded"
        );
        ensure!(v.fields.stream.read(cx).text().eq_ignore_ascii_case("a中c"));
        v.fields.stream = AddressInput::password(cx);
        v.fields.focus_stream = true;
        cx.notify();
        Ok::<_, anyhow::Error>(())
    })??;
    settle(cx).await;
    window.update(cx, |v, w, cx| {
        v.fields.stream.update(cx, |i, cx| {
            i.paste(ClipboardItem::new_string("密🔑B".into()), w, cx);
            let mut bounds = None;
            ensure!(i.text_for_range(0..4, &mut bounds, w, cx).as_deref() == Some("****"));
            ensure!(bounds == Some(0..4));
            Ok::<_, anyhow::Error>(())
        })
    })??;
    settle(cx).await;
    key(cx, "left")?;
    key(cx, "backspace")?;
    key(cx, "ctrl-z")?; // Password history must never be restorable.
    window.update(cx, |v, _, cx| {
        ensure!(v.fields.stream.read(cx).text() == "密B");
        v.fields.stream = AddressInput::multiline(String::new(), cx);
        v.fields.focus_stream = true;
        cx.notify();
        Ok::<_, anyhow::Error>(())
    })??;
    settle(cx).await;
    window.update(cx, |v, w, cx| {
        v.fields.stream.update(cx, |i, cx| {
            i.paste(
                ClipboardItem::new_string("首段\r\n\r\n第二段".into()),
                w,
                cx,
            );
        })
    })?;
    key(cx, "enter")?;
    settle(cx).await;
    window.update(cx, |v, _, cx| {
        let field = v.fields.stream.read(cx);
        ensure!(field.text() == "首段\n\n第二段\n" && field.layout_is_current());
        Ok::<_, anyhow::Error>(())
    })??;
    key(cx, "escape")?;
    settle(cx).await;
    window.update(cx, |v, _, cx| {
        ensure!(v.ui.stream.is_none() && v.fields.stream.read(cx).text().is_empty());
        v.send("settingsSection", json!("appearance"), cx);
        Ok::<_, anyhow::Error>(())
    })??;
    settle(cx).await;
    let accent = window.update(cx, |v, _, _| v.fields.accent.clone())?;
    super::super::quick_open::address::type_query(window, cx, accent, "fac").await?;
    let draft = window.update(cx, |v, _, cx| v.fields.accent.read(cx).text().to_owned())?;
    window.update(cx, |v, _, cx| {
        v.settings_scroll.scroll_to_bottom();
        cx.notify();
    })?;
    settle(cx).await;
    for &language in crate::player::locale::LANGUAGES {
        window.update(cx, |v, _, cx| {
            v.send("language", json!(language), cx);
        })?;
        settle(cx).await;
        let extent = window.update(cx, |v, _, _| v.settings_scroll.max_offset())?;
        cx.background_executor()
            .timer(Duration::from_millis(350))
            .await;
        window.update(cx, |v, w, cx| {
            ensure!(
                extent == v.settings_scroll.max_offset(),
                "settings reflow during {language} reveal"
            );
            ensure!(v.ui.language == language && v.ui.settings.as_deref() == Some("appearance"));
            ensure!(
                v.ui.label("settings.title").as_ref()
                    == crate::player::locale::label(language, "settings.title")
            );
            let input = v.fields.accent.read(cx);
            ensure!(
                input.text() == draft && input.is_focused(w),
                "lost draft or focus in {language}"
            );
            Ok::<_, anyhow::Error>(())
        })??;
    }
    eprintln!("CADENCE language changes preserve the appearance draft and focus");
    key(cx, "enter")?;
    window.update(cx, |v, _, _| {
        ensure!(
            v.ui.accent_override
                .as_ref()
                .is_some_and(|v| v.eq_ignore_ascii_case("#ffaacc"))
        );
        Ok::<_, anyhow::Error>(())
    })??;
    eprintln!("CADENCE end input stream=ok accent=ok IME=ok Unicode=ok paragraphs=ok");
    Ok(())
}
