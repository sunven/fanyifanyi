use super::{AbortRequest, HistoryKind, Services, engine_label, history_engine, screenshot, ui};
use fanyi_core::{Config, HistoryProvider, Model};
use fanyi_platform::{Capture, ScreenRect};
use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, Root, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    menu::{DropdownMenu, PopupMenuItem},
};
use std::sync::Arc;

const MIN: Pixels = px(8.);
const TOOLBAR_HEIGHT: Pixels = px(44.);

// Anchor the right edge so the bar stays aligned as the available actions change.
fn toolbar_origin(rect: Bounds<Pixels>, frame: Point<Pixels>) -> Point<Pixels> {
    let gap = px(8.);
    let below = rect.bottom() + gap;
    let y = if below + TOOLBAR_HEIGHT + gap <= frame.y {
        below
    } else {
        (rect.top() - gap - TOOLBAR_HEIGHT).max(gap)
    };
    point(rect.right().min(frame.x - gap), y)
}

fn surface(cx: &App) -> Div {
    h_flex()
        .gap_2()
        .rounded(px(12.))
        .bg(cx.theme().background)
        .border_1()
        .border_color(cx.theme().border)
        .text_color(cx.theme().foreground)
        .text_sm()
}

type Target = (HistoryProvider, Option<Model>);

fn retry_engines(config: &Config) -> impl Iterator<Item = Target> {
    [
        (HistoryProvider::Google, None),
        (HistoryProvider::Microsoft, None),
    ]
    .into_iter()
    .chain(
        config
            .models
            .iter()
            .cloned()
            .map(|model| (HistoryProvider::Ai, Some(model))),
    )
}

fn target_label((provider, model): &Target) -> &str {
    model
        .as_ref()
        .map_or_else(|| engine_label(provider), |model| &model.name)
}

fn prepare_selection<T>(
    config: &Config,
    rect: ScreenRect,
    cached: Option<(ScreenRect, T, String)>,
    retry: Option<Target>,
) -> (Option<(T, String)>, Target) {
    let cached = cached
        .filter(|(r, _, _)| *r == rect)
        .map(|(_, crop, text)| (crop, text));
    if let Some(target) = retry.filter(|_| cached.is_some()) {
        return (cached, target);
    }
    let provider = config.translation_provider.clone();
    let model = if provider == HistoryProvider::Ai {
        config.active_model().cloned()
    } else {
        None
    };
    (cached, (provider, model))
}

fn crop_rect(rect: Bounds<Pixels>) -> Option<ScreenRect> {
    (rect.size.width >= MIN && rect.size.height >= MIN).then(|| ScreenRect {
        x: rect.origin.x.into(),
        y: rect.origin.y.into(),
        width: rect.size.width.into(),
        height: rect.size.height.into(),
    })
}

#[derive(Clone, Copy)]
struct Drag {
    start: Point<Pixels>,
    original: Option<Bounds<Pixels>>,
}

impl Drag {
    fn begin(rect: Option<Bounds<Pixels>>, start: Point<Pixels>) -> Self {
        Self {
            start,
            original: rect.filter(|r| crop_rect(*r).is_some() && r.dilate(px(4.)).contains(&start)),
        }
    }

    fn edges(self, r: Bounds<Pixels>) -> (bool, bool, bool, bool) {
        let near = |a: Pixels, b: Pixels| (a - b).abs() <= px(4.);
        (
            near(self.start.x, r.left()),
            near(self.start.x, r.right()),
            near(self.start.y, r.top()),
            near(self.start.y, r.bottom()),
        )
    }

    fn cursor(self) -> CursorStyle {
        use CursorStyle::*;
        let Some(r) = self.original else {
            return Crosshair;
        };
        let (l, r, t, b) = self.edges(r);
        if l && t || r && b {
            ResizeUpLeftDownRight
        } else if l && b || r && t {
            ResizeUpRightDownLeft
        } else if l || r {
            ResizeLeftRight
        } else if t || b {
            ResizeUpDown
        } else {
            OpenHand
        }
    }

    fn rect(self, end: Point<Pixels>, frame: Point<Pixels>) -> Bounds<Pixels> {
        let zero = Point::default();
        let end = end.clamp(&zero, &frame);
        let Some(r) = self.original else {
            return Bounds::from_corners(self.start.min(&end), self.start.max(&end));
        };
        let delta = end - self.start;
        let (left, right, top, bottom) = self.edges(r);
        let mut a = r.origin;
        let mut b = r.bottom_right();
        if !left && !right && !top && !bottom {
            let limit = frame - (b - a);
            return Bounds::new((a + delta).clamp(&zero, &limit), r.size);
        }
        if left {
            a.x = (a.x + delta.x).clamp(px(0.), b.x - MIN);
        } else if right {
            b.x = (b.x + delta.x).clamp(a.x + MIN, frame.x);
        }
        if top {
            a.y = (a.y + delta.y).clamp(px(0.), b.y - MIN);
        } else if bottom {
            b.y = (b.y + delta.y).clamp(a.y + MIN, frame.y);
        }
        Bounds::from_corners(a, b)
    }
}

pub(super) fn select(
    capture: Capture,
    services: Services,
    cx: &mut App,
) -> Result<WindowHandle<Root>, String> {
    let display = capture.display;
    let id = cx
        .displays()
        .iter()
        .map(|d| d.id())
        .find(|id| u32::from(*id) == display.id)
        .ok_or("截图所在的显示器已断开")?;
    // GPUI's macOS backend positions windows relative to the specified display.
    let bounds = Bounds::new(
        Point::default(),
        size(display.bounds.width.into(), display.bounds.height.into()),
    );
    let options = WindowOptions {
        display_id: Some(id),
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        kind: WindowKind::PopUp,
        titlebar: None,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        ..Default::default()
    };
    cx.open_window(options, |window, cx| {
        let focus = cx.focus_handle();
        window.focus(&focus);
        let view = cx.new(|cx| Region {
            focus,
            frame: bounds.bottom_right(),
            capture: Arc::new(capture),
            images: RetainAllImageCache::new(cx),
            drag: None,
            selection: None,
            services,
            running: None,
            cached: None,
            retry: None,
            status: None,
        });
        cx.new(|cx| Root::new(view, window, cx))
    })
    .map_err(|e| format!("无法打开截图选区：{e}"))
}

struct Region {
    focus: FocusHandle,
    frame: Point<Pixels>,
    capture: Arc<Capture>,
    images: Entity<RetainAllImageCache>,
    drag: Option<Drag>,
    selection: Option<Bounds<Pixels>>,
    services: Services,
    running: Option<Task<()>>,
    status: Option<String>,
    cached: Option<(ScreenRect, Arc<Capture>, String)>,
    retry: Option<Target>,
}

impl Region {
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.running.is_some() || self.drag.is_some() {
            return;
        }
        let Some(rect) = self.selection.and_then(crop_rect) else {
            return;
        };
        let capture = self.capture.clone();
        let services = self.services.clone();
        let (cached, retry) = prepare_selection(
            services.config.read(cx),
            rect,
            self.cached.take(),
            self.retry.take(),
        );
        let (provider, model) = retry.clone();
        let engine = history_engine(provider.clone(), model.as_ref());
        self.status = Some(
            if cached.is_some() {
                "正在翻译…"
            } else {
                "正在本机识别英文…"
            }
            .into(),
        );
        self.running = Some(cx.spawn_in(window, async move |view, cx| {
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
            let (crop, text) = match recognized {
                Ok(pair) => pair,
                Err(e) => {
                    let _ = view.update(cx, |this, cx| this.failed(e, cx));
                    return;
                }
            };
            if view
                .update(cx, |this, cx| {
                    this.cached = Some((rect, crop.clone(), text.clone()));
                    this.status = Some("正在翻译…".into());
                    cx.notify();
                })
                .is_err()
            {
                return;
            }
            let translator = services.translator.clone();
            let dir = services.dir.clone();
            let source = text.clone();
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
            let _abort = AbortRequest(task.abort_handle());
            let result = task
                .await
                .unwrap_or_else(|e| Err(format!("翻译未完成：{e}")));
            let _ = cx.update(|window, cx| {
                view.update(cx, |this, cx| {
                    let translation = match result {
                        Ok(text) => text,
                        Err(e) => {
                            this.failed(format!("{}：{e}", target_label(&retry)), cx);
                            this.retry = Some(retry);
                            return;
                        }
                    };
                    if let Err(e) = screenshot::open(Some(crop), translation.clone(), cx) {
                        this.retry = Some(retry);
                        this.failed(e, cx);
                        return;
                    }
                    services.record(HistoryKind::Screenshot, text, translation, engine, cx);
                    window.remove_window();
                })
            });
        }));
        cx.notify();
    }

    fn failed(&mut self, error: String, cx: &mut Context<Self>) {
        self.running = None;
        self.status = Some(format!("{error} · 重新框选或按回车重试"));
        cx.notify();
    }

    fn finish(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(drag) = self.drag.take() {
            self.selection = Some(drag.rect(event.position, self.frame));
            cx.notify();
        }
    }

    fn toolbar(&self, rect: Bounds<Pixels>, cx: &Context<Self>) -> impl IntoElement + use<> {
        let can_retry = self.retry.is_some() && self.running.is_none();
        let bar = surface(cx)
            .h(TOOLBAR_HEIGHT)
            .px_2()
            .cursor(CursorStyle::Arrow)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                Button::new("cancel")
                    .small()
                    .h_7()
                    .ghost()
                    .label("取消")
                    .child(ui::keycap("Esc", cx))
                    .on_click(|_, window, _| window.remove_window()),
            )
            .when(can_retry, |bar| {
                let view = cx.weak_entity();
                let config = self.services.config.clone();
                let focus = self.focus.clone();
                bar.child(
                    Button::new("retry-engine")
                        .small()
                        .h_7()
                        .label("换引擎重试")
                        .dropdown_caret(true)
                        .dropdown_menu_with_anchor(Corner::BottomRight, move |mut menu, _, cx| {
                            for target in retry_engines(config.read(cx)) {
                                let label = target_label(&target).to_owned();
                                let view = view.clone();
                                menu = menu.item(PopupMenuItem::new(label).on_click(
                                    move |_, window, cx| {
                                        let _ = view.update(cx, |this, cx| {
                                            if this.selection == Some(rect)
                                                && this.running.is_none()
                                                && this.retry.is_some()
                                            {
                                                this.retry = Some(target.clone());
                                                this.submit(window, cx);
                                            }
                                        });
                                    },
                                ));
                            }
                            menu.action_context(focus.clone())
                                .scrollable(true)
                                .max_w(px(300.))
                        }),
                )
            })
            .when(self.running.is_none(), |bar| {
                bar.child(
                    ui::primary("translate", if can_retry { "重试" } else { "翻译" }, cx)
                        .small()
                        .h_7()
                        .child(ui::primary_keycap("↩", cx))
                        .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                )
            });
        anchored()
            .anchor(Corner::TopRight)
            .position(toolbar_origin(rect, self.frame))
            .snap_to_window_with_margin(px(8.))
            .child(bar)
    }
}

impl Render for Region {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cursor = self
            .drag
            .unwrap_or_else(|| Drag::begin(self.selection, window.mouse_position()))
            .cursor();
        let rect = self.selection.unwrap_or_default();
        let frame = self.frame;
        let shade = |x, y, w, h| {
            div()
                .absolute()
                .left(x)
                .top(y)
                .w(w)
                .h(h)
                .bg(rgba(0x10181870))
        };
        div()
            .size_full()
            .bg(black())
            .cursor(cursor)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => window.remove_window(),
                    "enter" => this.submit(window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    if this.running.is_some() {
                        return;
                    }
                    this.status = None;
                    this.retry = None;
                    let drag = Drag::begin(this.selection, e.position);
                    this.drag = Some(drag);
                    this.selection = drag.original;
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                if let Some(drag) = this.drag {
                    this.selection = Some(drag.rect(e.position, frame));
                    cx.notify();
                } else if Drag::begin(this.selection, e.position).cursor() != cursor {
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::finish))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::finish))
            .child(
                img(self.capture.path.clone())
                    .image_cache(&self.images)
                    .size_full()
                    .object_fit(ObjectFit::Fill)
                    .with_fallback(|| {
                        div()
                            .text_color(white())
                            .child("截图读取失败，请按 Esc 取消")
                            .into_any_element()
                    }),
            )
            .child(shade(px(0.), px(0.), frame.x, rect.top()))
            .child(shade(
                px(0.),
                rect.bottom(),
                frame.x,
                frame.y - rect.bottom(),
            ))
            .child(shade(px(0.), rect.top(), rect.left(), rect.size.height))
            .child(shade(
                rect.right(),
                rect.top(),
                frame.x - rect.right(),
                rect.size.height,
            ))
            .when(self.selection.is_some(), |panel| {
                panel.child(
                    div()
                        .absolute()
                        .left(rect.left())
                        .top(rect.top())
                        .w(rect.size.width)
                        .h(rect.size.height)
                        .border_1()
                        .border_color(white()),
                )
            })
            .when_some(self.status.clone(), |panel, status| {
                let bar_above_center = toolbar_origin(rect, frame).y < frame.y / 2.;
                panel.child(
                    surface(cx)
                        .absolute()
                        .map(|hint| {
                            if bar_above_center {
                                hint.bottom_8()
                            } else {
                                hint.top_8()
                            }
                        })
                        .left_8()
                        .max_w(frame.x - px(64.))
                        .px_3()
                        .py_2()
                        .when(self.running.is_none(), |hint| {
                            hint.text_color(cx.theme().danger)
                        })
                        .child(status),
                )
            })
            .when(self.drag.is_none(), |panel| {
                if crop_rect(rect).is_some() {
                    panel.child(self.toolbar(rect, cx))
                } else {
                    panel.child(
                        surface(cx)
                            .absolute()
                            .top_8()
                            .left_8()
                            .px_3()
                            .py_2()
                            .child("拖动框选英文区域")
                            .child(ui::keycap("Esc", cx))
                            .child("取消"),
                    )
                }
            })
    }
}
#[cfg(test)]
mod tests {
    use super::{Drag, ScreenRect, crop_rect, history_engine, prepare_selection, retry_engines};
    use fanyi_core::{Config, HistoryProvider};
    use gpui::{Bounds, Pixels, Point, point, px};

    fn p(x: f32, y: f32) -> Point<Pixels> {
        point(px(x), px(y))
    }

    #[test]
    fn toolbar_follows_the_selection_and_flips_near_the_bottom_edge() {
        let frame = p(800., 600.);
        let top = Bounds::from_corners(p(0., 0.), p(20., 12.));
        let bottom = Bounds::from_corners(p(700., 540.), frame);
        let full = Bounds::from_corners(p(0., 0.), frame);
        assert_eq!(super::toolbar_origin(top, frame), p(20., 20.));
        assert_eq!(super::toolbar_origin(bottom, frame), p(792., 488.));
        assert_eq!(super::toolbar_origin(full, frame), p(792., 8.));
    }

    #[test]
    fn retrying_with_another_engine_keeps_the_default_and_records_the_selected_model() {
        let mut config = Config::default();
        let mut second = config.models[0].clone();
        second.id = "alternate".into();
        second.name = "备用模型".into();
        config.models.push(second.clone());
        let targets: Vec<_> = retry_engines(&config).collect();
        assert_eq!(targets.len(), 4);
        assert_eq!(targets[0], (HistoryProvider::Google, None));
        assert_eq!(targets[1], (HistoryProvider::Microsoft, None));
        let rect = crop_rect(Bounds::from_corners(p(10., 10.), p(50., 40.))).unwrap();
        let cache = (rect, (), "recognized".to_string());
        let (cached, (provider, model)) =
            prepare_selection(&config, rect, Some(cache.clone()), Some(targets[3].clone()));
        assert_eq!(cached, Some(((), "recognized".to_string())));
        assert_eq!(model.as_ref(), Some(&second));
        let engine = history_engine(provider, model.as_ref());
        assert_eq!(engine.provider, HistoryProvider::Ai);
        assert_eq!(engine.model_id, Some(second.id));
        assert_eq!(engine.model_name, Some(second.name));
        assert_eq!(
            prepare_selection(
                &config,
                ScreenRect { x: 20., ..rect },
                Some(cache),
                Some(targets[3].clone())
            ),
            (None, (HistoryProvider::Google, None))
        );
        assert_eq!(config.active_model_id, "default-1");
    }

    #[test]
    fn a_web_retry_never_uses_the_default_ai_model() {
        let config = Config {
            translation_provider: HistoryProvider::Ai,
            ..Config::default()
        };
        let microsoft = (HistoryProvider::Microsoft, None);
        let rect = crop_rect(Bounds::from_corners(p(10., 10.), p(50., 40.))).unwrap();
        let cached = Some((rect, (), "recognized".to_string()));
        assert_eq!(
            prepare_selection(&config, rect, cached.clone(), Some(microsoft.clone())).1,
            microsoft
        );
        assert_eq!(
            prepare_selection(&config, rect, cached, None).1,
            (HistoryProvider::Ai, config.active_model().cloned())
        );
    }

    #[test]
    fn reverse_drag_clips_and_returns_local_points_for_crop() {
        let frame = p(100., 60.);
        let drag = Drag::begin(None, p(90., 45.));
        let rect = drag.rect(p(-12., 5.), frame);
        assert_eq!(
            crop_rect(rect),
            Some(ScreenRect {
                x: 0.,
                y: 5.,
                width: 90.,
                height: 40.
            })
        );
        assert_eq!(drag.rect(p(140., 95.), frame).bottom_right(), frame);
        assert!(crop_rect(drag.rect(p(87., 55.), frame)).is_none());
    }

    #[test]
    fn moving_selection_keeps_size_and_stays_inside_the_image() {
        let rect = Bounds::from_corners(p(10., 10.), p(50., 40.));
        let drag = Drag::begin(Some(rect), p(20., 20.));
        let moved = drag.rect(p(100., -30.), p(100., 60.));
        assert_eq!(moved.origin, p(60., 0.));
        assert_eq!(moved.size, rect.size);
    }

    #[test]
    fn resizing_leaves_opposite_edges_fixed_and_enforces_minimum() {
        let rect = Bounds::from_corners(p(10., 10.), p(50., 40.));
        let frame = p(100., 60.);
        let corner = Drag::begin(Some(rect), rect.origin).rect(p(80., 90.), frame);
        assert_eq!(
            corner,
            Bounds::from_corners(p(42., 32.), rect.bottom_right())
        );
        let edge = Drag::begin(Some(rect), p(50., 20.)).rect(p(180., 90.), frame);
        assert_eq!(edge, Bounds::from_corners(rect.origin, p(100., 40.)));
    }
}
