use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;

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
}
