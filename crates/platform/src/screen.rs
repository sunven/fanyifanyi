//! Display coordinates use logical points from the top left of the primary screen.
use objc2::{MainThreadMarker, msg_send};
use objc2_app_kit::{NSEvent, NSScreen};
use objc2_foundation::{NSRect, NSString};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Display {
    pub id: u32,
    pub bounds: ScreenRect,
    pub work_area: ScreenRect,
}

pub fn display() -> Result<Display, String> {
    under_pointer().map(|(display, _, _)| display)
}

fn under_pointer() -> Result<(Display, f64, f64), String> {
    let main = MainThreadMarker::new().ok_or("请在主线程读取显示器")?;
    let screens = NSScreen::screens(main);
    let primary_height = screens
        .firstObject()
        .ok_or("未找到显示器")?
        .frame()
        .size
        .height;
    let rect = |frame: NSRect| ScreenRect {
        x: frame.origin.x,
        y: primary_height - frame.origin.y - frame.size.height,
        width: frame.size.width,
        height: frame.size.height,
    };
    let mouse = NSEvent::mouseLocation();
    let (x, y) = (mouse.x, primary_height - mouse.y);
    for screen in screens.iter() {
        let bounds = rect(screen.frame());
        if (bounds.x..bounds.x + bounds.width).contains(&x)
            && (bounds.y..bounds.y + bounds.height).contains(&y)
        {
            let number = screen
                .deviceDescription()
                .objectForKey(&NSString::from_str("NSScreenNumber"))
                .ok_or("无法读取显示器编号")?;
            // NSScreenNumber is an NSNumber containing a CGDirectDisplayID.
            let id: u32 = unsafe { msg_send![&*number, unsignedIntValue] };
            return Ok((
                Display {
                    id,
                    bounds,
                    work_area: rect(screen.visibleFrame()),
                },
                x,
                y,
            ));
        }
    }
    Err("无法识别鼠标所在显示器".into())
}

pub fn popup_position(width: f64, height: f64) -> (f64, f64, f64) {
    let Ok((display, x, y)) = under_pointer() else {
        return (0., 0., height);
    };
    let area = display.work_area;
    let (top, available) = popup_vertical(y, area.y, area.height, height);
    (place(x, area.x, area.width, width), top, available)
}

// GPUI keeps the top edge fixed during resize. Leave room for the source
// and limit subsequent growth to the space below the initial anchor.
fn popup_vertical(cursor: f64, start: f64, available: f64, height: f64) -> (f64, f64) {
    let top = place(cursor, start, available, height);
    (top, start + available - top)
}

fn place(cursor: f64, start: f64, available: f64, size: f64) -> f64 {
    (cursor + 12.).clamp(start, start + (available - size).max(0.))
}

/// Keeps a private temporary directory alive until the last owner closes its window.
pub struct Capture {
    pub path: PathBuf,
    pub display: Display,
    _directory: tempfile::TempDir,
}

impl Capture {
    fn new(display: Display) -> Result<Self, String> {
        let directory = tempfile::Builder::new()
            .prefix("fanyifanyi-screen-")
            .tempdir()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            path: directory.path().join("capture.png"),
            display,
            _directory: directory,
        })
    }

    pub fn recognize(&self) -> Result<String, String> {
        use objc2::{AnyThread, ClassType, rc::autoreleasepool};

        use objc2_foundation::{NSArray, NSData, NSDictionary, NSString};
        use objc2_vision::{
            VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel,
        };

        autoreleasepool(|_| {
            let bytes = std::fs::read(&self.path)
                .map_err(|error| format!("读取截图文件失败: {}", error))?;
            let data = NSData::with_bytes(&bytes);
            let options = NSDictionary::new();

            let handler = VNImageRequestHandler::initWithData_options(
                VNImageRequestHandler::alloc(),
                &data,
                &options,
            );
            let request = unsafe { VNRecognizeTextRequest::init(VNRecognizeTextRequest::alloc()) };
            let english = NSString::from_str("en-US");
            let languages = NSArray::from_slice(&[&*english]);

            request.setRecognitionLanguages(&languages);
            request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
            request.setUsesLanguageCorrection(true);
            // Revision 3 can stall in E5RT on first use. Revision 2 supports our
            // English OCR without changing Accurate recognition or language correction.
            #[allow(deprecated)]
            unsafe {
                let revision = objc2_vision::VNRecognizeTextRequestRevision2;
                let supported: objc2::rc::Retained<objc2_foundation::NSIndexSet> =
                    objc2::msg_send![VNRecognizeTextRequest::class(), supportedRevisions];
                if supported.containsIndex(revision) {
                    request.setRevision(revision);
                }
            }
            let request_for_handler = request.clone().into_super().into_super();
            let requests = NSArray::<VNRequest>::from_retained_slice(&[request_for_handler]);
            handler
                .performRequests_error(&requests)
                .map_err(|error| format!("本地 OCR 失败: {:?}", error))?;

            let observations = request
                .results()
                .ok_or_else(|| "本地 OCR 没有返回结果".to_string())?;
            let mut lines = Vec::new();
            for observation in observations.iter() {
                let candidates = observation.topCandidates(1);
                let Some(candidate) = (unsafe { candidates.firstObject_unchecked() }) else {
                    continue;
                };
                let text = candidate.string().to_string();
                let text = text.trim();
                if !text.is_empty() {
                    lines.push(text.to_string());
                }
            }

            if lines.is_empty() {
                return Err("未识别到英文文本".to_string());
            }

            Ok(lines.join("\n"))
        })
    }

    /// The selection is relative to the top left of the captured image, in points.
    pub fn crop(&self, rect: ScreenRect) -> Result<Self, String> {
        let rect = validate_screen_region(rect)?;
        let frame = self.display.bounds;
        let image = image::open(&self.path).map_err(|e| format!("读取截图失败：{e}"))?;
        let sx = f64::from(image.width()) / frame.width;
        let sy = f64::from(image.height()) / frame.height;
        let x = (rect.x * sx).round() as u32;
        let y = (rect.y * sy).round() as u32;
        let right = (((rect.x + rect.width) * sx).round() as u32).min(image.width());
        let bottom = (((rect.y + rect.height) * sy).round() as u32).min(image.height());
        if right <= x || bottom <= y {
            return Err("截图区域超出图片范围".into());
        }
        let bounds = ScreenRect {
            x: frame.x + f64::from(x) / sx,
            y: frame.y + f64::from(y) / sy,
            width: f64::from(right - x) / sx,
            height: f64::from(bottom - y) / sy,
        };
        let selected = Self::new(Display {
            bounds,
            ..self.display
        })?;
        image
            .crop_imm(x, y, right - x, bottom - y)
            .save(&selected.path)
            .map_err(|e| format!("保存选区失败：{e}"))?;
        Ok(selected)
    }
}

pub fn capture(display: Display) -> Result<Capture, String> {
    let full = Capture::new(display)?;
    capture_screen_region_impl(display.bounds, &full.path)?;
    Ok(full)
}

fn validate_screen_region(region: ScreenRect) -> Result<ScreenRect, String> {
    if !region.x.is_finite()
        || !region.y.is_finite()
        || !region.width.is_finite()
        || !region.height.is_finite()
    {
        return Err("截图区域包含无效坐标".to_string());
    }
    if region.width < 2.0 || region.height < 2.0 {
        return Err("截图区域太小".to_string());
    }

    Ok(region)
}

fn rounded_capture_region(region: ScreenRect) -> Result<(i64, i64, u64, u64), String> {
    let region = validate_screen_region(region)?;
    Ok((
        region.x.round() as i64,
        region.y.round() as i64,
        region.width.round().max(2.0) as u64,
        region.height.round().max(2.0) as u64,
    ))
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

#[cfg(target_os = "macos")]
fn ensure_screen_capture_access() -> Result<(), String> {
    let allowed = unsafe { CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess() };
    if allowed {
        return Ok(());
    }

    Err("无法截图。请在 macOS 系统设置 > 隐私与安全性 > 屏幕录制 中允许 fanyifanyi。".to_string())
}

fn capture_screen_region_impl(region: ScreenRect, image_path: &Path) -> Result<(), String> {
    ensure_screen_capture_access()?;
    let (x, y, width, height) = rounded_capture_region(region)?;
    let rect = format!("{},{},{},{}", x, y, width, height);

    let output = Command::new("/usr/sbin/screencapture")
        .args(["-x", "-R", &rect])
        .arg(image_path)
        .output()
        .map_err(|error| format!("调用 macOS 截图失败: {}", error))?;

    if !output.status.success() || !image_path.exists() {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if detail.is_empty() {
            return Err(
                "无法截图。请在 macOS 系统设置 > 隐私与安全性 > 屏幕录制 中允许 fanyifanyi。"
                    .to_string(),
            );
        }
        return Err(format!(
            "无法截图。请检查屏幕录制权限。原始错误：{}",
            detail
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popup_fits_when_expanded_at_bottom_of_secondary_screen() {
        let (y, limit) = popup_vertical(845., -200., 1080., 216.);
        assert_eq!(limit, 216.);
        assert_eq!(y + limit, 880.);
        assert!(y + 216. <= 880.);
        assert_eq!(place(100., -200., 1080., 164.), 112.);
        assert_eq!(place(-25., -1512., 1512., 460.), -460.);
    }

    #[test]
    fn crop_on_retina_secondary_screen_keeps_only_selection_and_cleans_both_files() {
        let bounds = ScreenRect {
            x: -100.,
            y: 10.,
            width: 100.,
            height: 50.,
        };
        let full = Capture::new(Display {
            id: 7,
            bounds,
            work_area: bounds,
        })
        .unwrap();
        let image = image::RgbImage::from_fn(200, 100, |x, y| image::Rgb([x as u8, y as u8, 0]));
        image.save(&full.path).unwrap();
        let crop = full
            .crop(ScreenRect {
                x: 5.,
                y: 10.,
                width: 20.,
                height: 15.,
            })
            .unwrap();
        let full_path = full.path.clone();
        drop(full);
        assert!(!full_path.exists());
        let pixels = image::open(&crop.path).unwrap().to_rgb8();
        assert_eq!(pixels.dimensions(), (40, 30));
        assert_eq!(pixels.get_pixel(0, 0).0, [10, 20, 0]);
        assert_eq!(
            crop.display.bounds,
            ScreenRect {
                x: -95.,
                y: 20.,
                width: 20.,
                height: 15.
            }
        );
        let path = crop.path.clone();
        drop(crop);
        assert!(!path.exists());
    }

    #[test]
    fn recognizes_wide_screenshot_text_with_vision() {
        let bounds = ScreenRect {
            x: 0.,
            y: 0.,
            width: 1394.,
            height: 152.,
        };
        let full = Capture::new(Display {
            id: 1,
            bounds,
            work_area: bounds,
        })
        .unwrap();
        std::fs::write(
            &full.path,
            include_bytes!("../tests/fixtures/screenshot-ocr.png"),
        )
        .unwrap();
        let selected = full
            .crop(ScreenRect {
                x: 20.,
                y: 70.,
                width: 1360.,
                height: 50.,
            })
            .unwrap();
        let text = selected.recognize().unwrap();
        assert!(text.contains("Screenshot reading overlay"), "{text}");
        assert!(text.contains("original screenshot"), "{text}");
    }
}
