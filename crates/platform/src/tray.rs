use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;
use std::sync::{Arc, Mutex, Weak};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent, TrayIconId};

pub struct TrayIcon {
    _icon: tray_icon::TrayIcon,
    _handler: Arc<Handler>,
}

struct Handler {
    id: TrayIconId,
    on_click: Box<dyn Fn() + Send + Sync>,
}

// tray-icon installs a process-wide handler once. The icon owns the actual callback.
static HANDLER: Mutex<Weak<Handler>> = Mutex::new(Weak::new());

fn listen(
    id: TrayIconId,
    on_click: impl Fn() + Send + Sync + 'static,
) -> Result<Arc<Handler>, String> {
    let mut current = HANDLER.lock().unwrap();
    if current.upgrade().is_some() {
        return Err("菜单栏图标已创建".into());
    }
    let handler = Arc::new(Handler {
        id,
        on_click: Box::new(on_click),
    });
    *current = Arc::downgrade(&handler);
    Ok(handler)
}

fn dispatch(event: TrayIconEvent) {
    if let TrayIconEvent::Click {
        id,
        button: MouseButton::Left,
        button_state: MouseButtonState::Up,
        ..
    } = event
    {
        let handler = HANDLER.lock().unwrap().upgrade();
        if let Some(handler) = handler
            && handler.id == id
        {
            (handler.on_click)();
        }
    }
}

/// Create on the macOS main thread and keep the returned handle until app exit.
pub fn create(on_click: impl Fn() + Send + Sync + 'static) -> Result<TrayIcon, String> {
    let pixels = image::load_from_memory(include_bytes!("../../../assets/64x64.png"))
        .map_err(|e| format!("读取菜单栏图标失败：{e}"))?
        .into_rgba8();
    let (width, height) = pixels.dimensions();
    let icon = Icon::from_rgba(pixels.into_raw(), width, height)
        .map_err(|e| format!("加载菜单栏图标失败：{e}"))?;
    let builder = TrayIconBuilder::new()
        .with_icon(icon)
        .with_tooltip("打开翻译翻译")
        .with_menu_on_left_click(false);
    let handler = listen(builder.id().clone(), on_click)?;
    TrayIconEvent::set_event_handler(Some(dispatch));
    let icon = builder
        .build()
        .map_err(|e| format!("创建菜单栏图标失败：{e}"))?;
    Ok(TrayIcon {
        _icon: icon,
        _handler: handler,
    })
}

fn window_index(title: &str, titles: impl Iterator<Item = String>) -> Option<usize> {
    if title.is_empty() {
        return None;
    }
    let mut matches = titles.enumerate().filter(|(_, name)| name == title);
    let (index, _) = matches.next()?;
    matches.next().is_none().then_some(index)
}

/// Keep settings and translation overlays visible when the main window closes.
pub fn hide_window(title: &str) -> bool {
    let Some(main) = MainThreadMarker::new() else {
        return false;
    };
    let windows = NSApplication::sharedApplication(main).windows();
    let Some(index) = window_index(
        title,
        windows.iter().map(|window| window.title().to_string()),
    ) else {
        return false;
    };
    let window = windows.objectAtIndex(index);
    window.orderOut(None);
    !window.isVisible()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn hiding_the_main_window_requires_a_unique_nonempty_title() {
        let titles = ["", "fanyifanyi", "设置"].map(String::from);
        assert_eq!(
            window_index("fanyifanyi", titles.clone().into_iter()),
            Some(1)
        );
        assert_eq!(window_index("", titles.clone().into_iter()), None);
        assert_eq!(window_index("missing", titles.into_iter()), None);
        let duplicate = ["fanyifanyi", "fanyifanyi"].map(String::from);
        assert_eq!(window_index("fanyifanyi", duplicate.into_iter()), None);
    }

    #[test]
    fn only_a_left_click_on_the_live_icon_opens_the_main_window() {
        let (tx, rx) = mpsc::channel();
        let registration = listen(TrayIconId::new("main"), move || tx.send(()).unwrap()).unwrap();
        let click = |id, button, button_state| {
            dispatch(TrayIconEvent::Click {
                id: TrayIconId::new(id),
                button,
                button_state,
                position: Default::default(),
                rect: Default::default(),
            });
        };
        click("other", MouseButton::Left, MouseButtonState::Up);
        click("main", MouseButton::Right, MouseButtonState::Up);
        click("main", MouseButton::Left, MouseButtonState::Down);
        assert!(rx.try_recv().is_err());
        click("main", MouseButton::Left, MouseButtonState::Up);
        assert_eq!(rx.try_recv(), Ok(()));
        drop(registration);
        click("main", MouseButton::Left, MouseButtonState::Up);
        assert_eq!(rx.try_recv(), Err(mpsc::TryRecvError::Disconnected));
    }
}
