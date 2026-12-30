use super::*;
use fanyi_platform::{Capture, ScreenRect};
use gpui_component::{h_flex, v_flex};

mod session;

use session::{Attempt, Lifecycle, Status, retry_engines};
pub(super) use session::{Target, target_label};

const HEADER_HEIGHT: Pixels = px(44.);
const BODY_X: Pixels = px(16.);
const BODY_Y: Pixels = px(12.);
const FONT_SIZE: Pixels = px(16.);
const LINE_HEIGHT: Pixels = px(24.);

#[derive(Clone, Copy, Default)]
pub(super) enum Activity<H = WindowHandle<Root>> {
    #[default]
    Idle,
    Capturing,
    Selecting(H),
}

impl<H: PartialEq> Activity<H> {
    fn release(&mut self, owner: H) {
        if matches!(self, Self::Selecting(current) if *current == owner) {
            *self = Self::Idle;
        }
    }
}

impl Activity {
    pub(super) fn focus_if_active(self, cx: &mut impl AppContext) -> bool {
        match self {
            Self::Idle => false,
            Self::Capturing => true,
            Self::Selecting(window) => window
                .update(cx, |_, window, _| window.activate_window())
                .is_ok(),
        }
    }
}

pub(super) fn start(services: Services, cx: &mut App) {
    let session = services.screenshot.clone();
    if session.get().focus_if_active(cx) {
        return;
    }
    session.set(Activity::Capturing);
    popup::close(&services, cx);
    let display = fanyi_platform::display();
    // GPUI queues the native window close on the foreground executor.
    cx.spawn(async move |cx| {
        let capture = cx
            .background_executor()
            .spawn(async move { display.and_then(fanyi_platform::capture) })
            .await;
        let _ = cx.update(|cx| {
            match capture.and_then(|capture| region::select(capture, services, cx)) {
                Ok(handle) => session.set(Activity::Selecting(handle)),
                Err(error) => {
                    session.set(Activity::Idle);
                    if let Err(e) = open(None, error, cx) {
                        eprintln!("{e}");
                    }
                }
            }
        });
    })
    .detach();
}

pub(super) struct Selection {
    lifecycle: Lifecycle<Arc<Capture>>,
    services: Services,
}

impl Selection {
    pub(super) fn new(
        capture: Capture,
        services: Services,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let activity = services.screenshot.clone();
        let owner = WindowHandle::<Root>::new(window.window_handle().window_id());
        cx.on_release(move |this, _| {
            this.lifecycle.cancel(&mut (), |_| {});
            let mut current = activity.get();
            current.release(owner);
            activity.set(current);
        })
        .detach();
        Self {
            lifecycle: Lifecycle::new(Arc::new(capture)),
            services,
        }
    }

    pub(super) fn capture(&self) -> &Arc<Capture> {
        self.lifecycle.capture()
    }

    pub(super) fn status(&self) -> Status<'_> {
        self.lifecycle.status()
    }

    pub(super) fn retry_targets(&self, cx: &App) -> Vec<Target> {
        retry_engines(self.services.config.read(cx)).collect()
    }

    pub(super) fn selection_changed(&mut self, cx: &mut Context<Self>) -> bool {
        let allowed = self.lifecycle.selection_changed();
        if allowed {
            cx.notify();
        }
        allowed
    }

    pub(super) fn submit(&mut self, rect: ScreenRect, window: &mut Window, cx: &mut Context<Self>) {
        self.start(rect, None, window, cx);
    }

    pub(super) fn retry(
        &mut self,
        rect: ScreenRect,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start(rect, Some(target), window, cx);
    }

    fn start(
        &mut self,
        rect: ScreenRect,
        target: Option<Target>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let config = self.services.config.read(cx).clone();
        let services = self.services.clone();
        let capture = self.lifecycle.capture().clone();
        let launch = |attempt, cached| Self::launch(capture, services, attempt, cached, window, cx);
        let changed = if let Some(target) = target {
            self.lifecycle.retry(rect, target, &config, launch)
        } else {
            self.lifecycle.submit(rect, &config, launch)
        };
        if changed {
            cx.notify();
        }
    }

    fn launch(
        capture: Arc<Capture>,
        services: Services,
        attempt: Attempt,
        cached: Option<(Arc<Capture>, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        cx.spawn_in(window, async move |session, cx| {
            let rect = attempt.rect();
            let recognized = cx
                .background_executor()
                .spawn(async move {
                    if let Some(pair) = cached {
                        return Ok(pair);
                    }
                    let crop = capture.crop(rect)?;
                    let text = crop.recognize()?;
                    Ok::<_, String>((Arc::new(crop), text))
                })
                .await;
            let source = recognized.as_ref().ok().map(|(_, text)| text.clone());
            let task = session
                .update(cx, |this, cx| {
                    let accepted = this.lifecycle.recognized(&attempt, recognized);
                    cx.notify();
                    if !accepted {
                        return None;
                    }
                    let source = source.expect("accepted recognition has text");
                    let translator = services.translator.clone();
                    let dir = services.dir.clone();
                    let (provider, model) = attempt.target().clone();
                    let task = services.runtime.spawn(async move {
                        translator
                            .translate(
                                &dir,
                                provider,
                                model.as_ref(),
                                &source,
                                HistoryKind::Screenshot,
                            )
                            .await
                    });
                    this.lifecycle
                        .attach_translation(&attempt, AbortRequest(task.abort_handle()))
                        .then_some(task)
                })
                .ok()
                .flatten();
            let Some(task) = task else {
                return;
            };
            let result = task
                .await
                .unwrap_or_else(|e| Err(format!("翻译未完成：{e}")));
            let _ = cx.update(|window, cx| {
                session.update(cx, |this, cx| this.finish(&attempt, result, window, cx))
            });
        })
    }

    fn finish(
        &mut self,
        attempt: &Attempt,
        result: Result<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let services = self.services.clone();
        if self.lifecycle.finish(
            attempt,
            result,
            &mut (&mut *window, &mut *cx),
            |crop, text, (_, cx)| open(Some(crop), text, cx),
            |history, (_, cx)| {
                services.record(
                    history.kind,
                    history.source_text,
                    history.translated_text,
                    history.engine,
                    cx,
                );
            },
            |(window, _)| window.remove_window(),
        ) {
            cx.notify();
        }
    }

    pub(super) fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .lifecycle
            .cancel(window, |window| window.remove_window())
        {
            cx.notify();
        }
    }
}

fn layout(rect: ScreenRect, area: ScreenRect, mut measure: impl FnMut(f64) -> f64) -> ScreenRect {
    let available_width = (area.width - 24.).max(1.);
    let available_height = (area.height - 24.).max(1.);
    let mut width = rect.width.min(available_width);
    let mut height = rect.height;
    if width < 240. || height > available_height || measure(width) > height {
        width = rect.width.clamp(420., 640.).min(available_width);
        height = measure(width)
            .ceil()
            .clamp(120., 560.)
            .min(available_height);
    }
    ScreenRect {
        x: (rect.x - area.x - 12.).clamp(0., available_width - width) + area.x + 12.,
        y: (rect.y - area.y - 12.).clamp(0., available_height - height) + area.y + 12.,
        width,
        height,
    }
}

pub(super) fn open(
    original: Option<Arc<Capture>>,
    text: String,
    cx: &mut App,
) -> Result<(), String> {
    let bounds = if let Some(crop) = &original {
        let rect = layout(crop.display.bounds, crop.display.work_area, |width| {
            // Match the outer border and GPUI Input's 10px right margin for wrapping.
            let width = (px(width as f32) - BODY_X * 2. - px(12.)).max(px(1.));
            let rows = ui::wrapped_rows(&text, width, FONT_SIZE, usize::MAX, cx);
            (HEADER_HEIGHT + BODY_Y * 2. + px(2.) + LINE_HEIGHT * rows as f32).into()
        });
        Bounds::new(
            point(rect.x.into(), rect.y.into()),
            size(rect.width.into(), rect.height.into()),
        )
    } else {
        Bounds::centered(None, size(px(420.), px(180.)), cx)
    };
    cx.open_window(
        WindowOptions {
            kind: WindowKind::PopUp,
            titlebar: None,
            is_minimizable: false,
            is_resizable: false,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        },
        |window, cx| {
            let focus = cx.focus_handle();
            window.focus(&focus);
            let reader = cx.new(|cx| {
                let result = cx.new(|cx| {
                    InputState::new(window, cx)
                        .multi_line(true)
                        .default_value(text)
                });
                Reader {
                    focus,
                    original,
                    show_image: false,
                    result,
                    images: RetainAllImageCache::new(cx),
                }
            });
            cx.new(|cx| Root::new(reader, window, cx))
        },
    )
    .map(|_| ())
    .map_err(|e| format!("无法打开截图翻译窗口：{e}"))
}

struct Reader {
    focus: FocusHandle,
    original: Option<Arc<Capture>>,
    show_image: bool,
    result: Entity<InputState>,
    images: Entity<RetainAllImageCache>,
}

impl Render for Reader {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .border_1()
            .border_color(cx.theme().border)
            .track_focus(&self.focus)
            .capture_key_down(|event, window, cx| {
                if event.keystroke.key == "escape" {
                    window.remove_window();
                    cx.stop_propagation();
                }
            })
            .child(
                h_flex()
                    .flex_shrink_0()
                    .h(HEADER_HEIGHT)
                    .px_2()
                    .gap_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .when(self.original.is_some(), |bar| {
                        let tabs = [(false, "译文"), (true, "原图")].map(|(image, label)| {
                            ui::segment(label, label, self.show_image == image, cx).on_click(
                                cx.listener(move |reader, _, window, cx| {
                                    reader.show_image = image;
                                    window.focus(&reader.focus);
                                    cx.notify();
                                }),
                            )
                        });
                        bar.child(ui::segments(cx).children(tabs))
                    })
                    .when(self.original.is_none(), |bar| {
                        bar.child(
                            div()
                                .pl_2()
                                .text_sm()
                                .text_color(cx.theme().danger)
                                .child("截图失败"),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .cursor_move()
                            .on_mouse_down(MouseButton::Left, |_, window, _| {
                                window.start_window_move()
                            }),
                    )
                    .child(ui::close_button(cx).on_click(|_, window, _| window.remove_window())),
            )
            .child(
                if let Some(crop) = self.original.as_ref().filter(|_| self.show_image) {
                    let rect = crop.display.bounds;
                    div()
                        .id("original")
                        .flex_1()
                        .min_h_0()
                        .overflow_scroll()
                        .child(
                            img(crop.path.clone())
                                .image_cache(&self.images)
                                .w(px(rect.width as f32))
                                .h(px(rect.height as f32))
                                .object_fit(ObjectFit::Fill)
                                .with_fallback(|| {
                                    div()
                                        .p_4()
                                        .text_sm()
                                        .child("原图加载失败，可切回译文")
                                        .into_any_element()
                                }),
                        )
                        .into_any_element()
                } else {
                    div()
                        .flex_1()
                        .min_h_0()
                        .child(
                            Input::new(&self.result)
                                .h_full()
                                .px(BODY_X)
                                .py(BODY_Y)
                                .text_size(FONT_SIZE)
                                .line_height(LINE_HEIGHT)
                                .appearance(false)
                                .disabled(true),
                        )
                        .into_any_element()
                },
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{ScreenRect, layout};
    const AREA: ScreenRect = ScreenRect {
        x: -1440.,
        y: 24.,
        width: 1440.,
        height: 800.,
    };

    #[test]
    fn only_the_current_selector_can_release_capture_admission() {
        use super::Activity;
        let mut activity = Activity::Selecting(7_u64);
        activity.release(6);
        assert!(matches!(activity, Activity::Selecting(7)));
        activity.release(7);
        assert!(matches!(activity, Activity::Idle));
        activity = Activity::Capturing;
        activity.release(7);
        assert!(matches!(activity, Activity::Capturing));
    }

    #[test]
    fn preserves_readable_selection_and_respects_secondary_display_edges() {
        let selection = ScreenRect {
            x: -630.,
            y: 80.,
            width: 320.,
            height: 280.,
        };
        assert_eq!(layout(selection, AREA, |_| 220.), selection);
        let small = ScreenRect {
            x: -38.,
            y: 802.,
            width: 24.,
            height: 14.,
        };
        assert_eq!(
            layout(small, AREA, |_| 64.),
            ScreenRect {
                x: -432.,
                y: 692.,
                width: 420.,
                height: 120.
            }
        );
    }

    #[test]
    fn rewraps_long_translation_and_caps_height_for_scrolling() {
        let selection = ScreenRect {
            x: -1440.,
            y: 0.,
            width: 250.,
            height: 150.,
        };
        assert_eq!(
            layout(selection, AREA, |width| if width < 420. {
                400.
            } else {
                208.
            }),
            ScreenRect {
                x: -1428.,
                y: 36.,
                width: 420.,
                height: 208.
            }
        );
        assert_eq!(layout(selection, AREA, |_| 1100.).height, 560.);
    }
}
