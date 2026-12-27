use fanyi_platform::tray;
use gpui::{App, WindowHandle};
use gpui_component::Root;

pub(super) fn install(main: WindowHandle<Root>, cx: &mut App) {
    let (sender, mut clicks) = tokio::sync::mpsc::channel(1);
    let mut icon = tray::create(move || {
        let _ = sender.try_send(());
    })
    .map_err(|error| eprintln!("{error}"))
    .ok();
    let can_hide = icon.is_some();
    if let Err(error) = main.update(cx, |_, window, cx| {
        window.on_window_should_close(cx, move |window, cx| {
            let title = window.window_title();
            // Let AppKit finish the close callback before changing the key window.
            cx.spawn(async move |cx| {
                if !can_hide || !tray::hide_window(&title) {
                    let _ = main.update(cx, |_, window, _| window.minimize_window());
                }
            })
            .detach();
            false
        });
    }) {
        eprintln!("无法设置主窗口关闭行为：{error}");
        return;
    }
    cx.on_app_quit(move |_| {
        icon.take();
        async {}
    })
    .detach();
    cx.spawn(async move |cx| {
        while clicks.recv().await.is_some() {
            if main
                .update(cx, |_, window, cx| {
                    cx.activate(true);
                    window.activate_window();
                })
                .is_err()
            {
                break;
            }
        }
    })
    .detach();
}
