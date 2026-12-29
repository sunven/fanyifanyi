pub mod hotkeys;
pub mod install;
mod screen;
pub mod selection;
mod webkit;
mod window;

pub use screen::{Capture, Display, ScreenRect, capture, display, popup_position};
pub use webkit::{LegacySettings, read_legacy_settings};
pub use window::hide_window;

pub fn local_timestamp(milliseconds: u64) -> String {
    use objc2_foundation::{NSDate, NSDateFormatter, NSDateFormatterStyle};

    let date = NSDate::dateWithTimeIntervalSince1970(milliseconds as f64 / 1000.);
    NSDateFormatter::localizedStringFromDate_dateStyle_timeStyle(
        &date,
        NSDateFormatterStyle::ShortStyle,
        NSDateFormatterStyle::ShortStyle,
    )
    .to_string()
}

#[test]
fn local_timestamp_displays_date_and_time_from_milliseconds() {
    let instant = 1_800_000_000_000;
    let label = local_timestamp(instant);
    assert!(!label.is_empty());
    assert_eq!(label, local_timestamp(instant + 1));
    assert_ne!(label, local_timestamp(instant + 60_000));
    assert_ne!(label, local_timestamp(instant + 86_400_000));
}
