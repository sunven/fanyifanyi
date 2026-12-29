use fanyi_platform::hide_window;
use gpui::{App, Global, WindowHandle};
use gpui_component::Root;

struct MainWindow(WindowHandle<Root>);

impl Global for MainWindow {}

pub(super) fn install(main: WindowHandle<Root>, cx: &mut App) {
    cx.set_global(MainWindow(main));
    if let Err(error) = main.update(cx, |_, window, cx| {
        window.on_window_should_close(cx, move |window, cx| {
            let title = window.window_title();
            // Let AppKit finish the close callback before changing the key window.
            cx.spawn(async move |cx| {
                if !hide_window(&title) {
                    let _ = main.update(cx, |_, window, _| window.minimize_window());
                }
            })
            .detach();
            false
        });
    }) {
        eprintln!("无法设置主窗口关闭行为：{error}");
    }
}

pub(super) fn show_main(cx: &mut App) {
    let Some(&MainWindow(main)) = cx.try_global::<MainWindow>() else {
        return;
    };
    let _ = main.update(cx, |_, window, cx| {
        cx.activate(true);
        window.activate_window();
    });
}
