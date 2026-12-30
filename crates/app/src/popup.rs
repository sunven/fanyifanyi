use super::*;
use fanyi_platform::{hotkeys::Action, popup_position, selection};
use gpui_component::Sizable;

const WIDTH: f32 = 460.;
// Outer padding, border and the editor’s right margin.
const READING_WIDTH: Pixels = px(WIDTH - 32. - 2. - 10.);

pub(super) struct Popup {
    origin: Option<i32>,
    source_rows: Option<usize>,
    max_height: f64,
    _activation: Subscription,
}

fn with_popup<T>(
    services: &Services,
    cx: &mut impl AppContext,
    update: impl FnOnce(&mut Desk, &mut Window) -> T,
) -> Option<T> {
    let handle = services.popup_window.get()?;
    handle
        .update(cx, |root, window, cx| {
            let view = root.view().clone().downcast::<Desk>().ok()?;
            Some(view.update(cx, |desk, _| update(desk, window)))
        })
        .ok()
        .flatten()
}

pub(super) fn close(services: &Services, cx: &mut impl AppContext) {
    with_popup(services, cx, Desk::close_popup);
}

fn should_read(action: Action, screenshot_active: bool, popup_active: bool) -> bool {
    match action {
        Action::Screenshot => false,
        Action::Selection => !screenshot_active && !popup_active,
        Action::Clipboard => !screenshot_active,
    }
}

pub(super) fn listen(
    services: Services,
    mut events: tokio::sync::mpsc::UnboundedReceiver<Action>,
    cx: &mut App,
) {
    cx.spawn(async move |cx| {
        while let Some(action) = events.recv().await {
            if action == Action::Screenshot {
                let _ = cx.update(|cx| screenshot::start(services.clone(), cx));
                continue;
            }
            let (active, previous) = with_popup(&services, cx, |desk, window| {
                (
                    window.is_window_active(),
                    desk.popup.as_ref().unwrap().origin,
                )
            })
            .unwrap_or_default();
            if !should_read(
                action,
                services.screenshot.get().focus_if_active(cx),
                active,
            ) {
                continue;
            }
            let frontmost = selection::frontmost_pid();
            let origin = frontmost.or(previous);
            let text = source(
                action,
                async || {
                    let pid = frontmost.ok_or("请先在其他应用中选择文字。")?;
                    cx.background_executor()
                        .spawn(async move { selection::read_selection(pid) })
                        .await
                },
                || {
                    cx.update(|cx| cx.read_from_clipboard()?.text())
                        .ok()
                        .flatten()
                },
            )
            .await;
            if !events.is_empty()
                || services.screenshot.get().focus_if_active(cx)
                || (action == Action::Selection && selection::frontmost_pid() != frontmost)
            {
                continue;
            }
            // The old window may have closed during the asynchronous selection read.
            if let Ok(value) = &text
                && with_popup(&services, cx, |desk, window| {
                    if value != desk.requests.source() {
                        return false;
                    }
                    desk.popup.as_mut().unwrap().origin = origin;
                    window.activate_window();
                    true
                })
                .unwrap_or(false)
            {
                continue;
            }
            // GPUI only accepts a new window origin when opening the window.
            close(&services, cx);
            let width = f64::from(WIDTH);
            let Ok(height) = cx.update(|cx| {
                popup_height(result_rows(text.as_deref().unwrap_or_default(), cx), None)
            }) else {
                return;
            };
            let (x, y, max_height) = popup_position(width, height + source_height(4) + 8.);
            let bounds = Bounds::new(
                point(px(x as f32), px(y as f32)),
                size(px(width as f32), px(height.min(max_height) as f32)),
            );
            let options = WindowOptions {
                kind: WindowKind::PopUp,
                titlebar: None,
                is_resizable: false,
                is_minimizable: false,
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            };
            match cx.open_window(options, |window, cx| {
                let view = cx.new(|cx| {
                    let mut desk = Desk::new(services.clone(), window, cx);
                    desk.popup = Some(Popup {
                        origin,
                        source_rows: None,
                        max_height,
                        _activation: cx.observe_window_activation(window, |desk, window, _| {
                            if !window.is_window_active() {
                                desk.close_popup(window);
                            }
                        }),
                    });
                    desk.show_source(text, window, cx);
                    desk
                });
                cx.new(|cx| Root::new(view, window, cx))
            }) {
                Ok(handle) => services.popup_window.set(Some(handle)),
                Err(error) => eprintln!("无法打开快捷翻译浮窗：{error}"),
            }
        }
    })
    .detach();
}

fn result_rows(text: &str, cx: &App) -> usize {
    ui::wrapped_rows(text, READING_WIDTH, px(16.), 13, cx)
}

fn source_height(rows: usize) -> f64 {
    16. + rows.clamp(1, 4) as f64 * 20.
}

fn popup_height(rows: usize, source_rows: Option<usize>) -> f64 {
    let content = rows.clamp(2, 13) as f64 * 24.;
    108. + content + source_rows.map_or(0., |rows| source_height(rows) + 8.)
}

impl Desk {
    fn show_source(
        &mut self,
        text: Result<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.source_error = text.as_ref().err().cloned();
        let config = self.services.config.read(cx).clone();
        let services = self.services.clone();
        self.requests
            .show_source(text.unwrap_or_default(), &config, |request| {
                services.launch_request(request, window, cx)
            });
        self.input.update(cx, |input, cx| {
            input.set_value(self.requests.source().to_owned(), window, cx)
        });
        self.output
            .update(cx, |output, cx| output.focus(window, cx));
        self.refresh_output(window, cx);
        cx.notify();
    }

    fn close_popup(&mut self, window: &mut Window) {
        self.services.popup_window.take();
        self.requests.cancel();
        window.remove_window();
    }

    fn dismiss(&mut self, window: &mut Window) {
        self.close_popup(window);
        if let Some(pid) = self.popup.as_ref().and_then(|popup| popup.origin) {
            selection::restore_focus(pid);
        }
    }

    pub(super) fn render_popup(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let source_rows = self.popup.as_ref().unwrap().source_rows;
        let expanded = source_rows.is_some();
        let has_source = !self.requests.source().is_empty();
        let state = self.requests.status();
        let error = self.source_error.as_deref().or(state.error).or(self
            .services
            .history_changed
            .read(cx)
            .as_deref());
        div()
            .size_full()
            .flex()
            .flex_col()
            .px_4()
            .py_3()
            .gap_2()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .capture_key_down(cx.listener(|desk, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    desk.dismiss(window);
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .font_medium()
                            .text_color(cx.theme().secondary_foreground)
                            .child(if state.active.is_some() {
                                "翻译中…"
                            } else if state.stopped {
                                "已停止"
                            } else {
                                "快捷翻译"
                            }),
                    )
                    .when(has_source, |bar| {
                        bar.child(
                            Button::new("source")
                                .small()
                                .ghost()
                                .icon(if expanded {
                                    IconName::ChevronUp
                                } else {
                                    IconName::ChevronDown
                                })
                                .label(if expanded {
                                    "收起原文"
                                } else {
                                    "显示原文"
                                })
                                .on_click(cx.listener(|desk, _, window, cx| {
                                    let popup = desk.popup.as_mut().unwrap();
                                    popup.source_rows = popup.source_rows.is_none().then(|| {
                                        ui::wrapped_rows(
                                            desk.requests.source(),
                                            READING_WIDTH - px(24.),
                                            px(14.),
                                            4,
                                            cx,
                                        )
                                    });
                                    desk.resize_popup(window, cx);
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        ui::close_button(cx)
                            .on_click(cx.listener(|desk, _, window, _| desk.dismiss(window))),
                    ),
            )
            .when_some(source_rows, |panel, rows| {
                panel.child(
                    div()
                        .bg(cx.theme().sidebar)
                        .rounded(px(8.))
                        .h(px(source_height(rows) as f32))
                        .child(
                            Input::new(&self.input)
                                .h_full()
                                .px_3()
                                .py_2()
                                .text_sm()
                                .line_height(px(20.))
                                .disabled(true)
                                .appearance(false),
                        ),
                )
            })
            .when_some(error, |panel, error| {
                panel.child(
                    div()
                        .id("popup-error")
                        .max_h(px(48.))
                        .overflow_y_scroll()
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child(error.to_owned()),
                )
            })
            .when(
                !has_source && self.source_error.as_deref() == Some(selection::PERMISSION_REQUIRED),
                |panel| {
                    panel.child(
                        Button::new("open-accessibility")
                            .small()
                            .label("打开辅助功能设置")
                            .on_click(cx.listener(|desk, _, _, cx| {
                                if let Err(message) = selection::open_accessibility_settings() {
                                    desk.source_error = Some(message.into());
                                    cx.notify();
                                }
                            })),
                    )
                },
            )
            .child(
                div().flex_1().min_h_0().child(
                    Input::new(&self.output)
                        .h_full()
                        .p_0()
                        .text_base()
                        .line_height(px(24.))
                        .disabled(true)
                        .appearance(false),
                ),
            )
            .when(has_source, |panel| {
                panel.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .pt_2()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .child(self.providers(cx))
                        .child(div().flex_1())
                        .when_some(state.active, |bar, id| {
                            bar.child(Button::new("stop").small().label("停止").on_click(
                                cx.listener(move |desk, _, _, cx| {
                                    if desk.requests.stop(id) {
                                        cx.notify();
                                    }
                                }),
                            ))
                        })
                        .when(
                            self.source_error.is_some() || state.error.is_some() || state.stopped,
                            |bar| {
                                bar.child(ui::primary("retry", "重试", cx).small().on_click(
                                    cx.listener(|desk, _, window, cx| desk.start(window, cx)),
                                ))
                            },
                        )
                        .when(self.requests.result().is_some(), |bar| {
                            bar.child(
                                ui::primary("copy", "复制译文", cx)
                                    .small()
                                    .h_7()
                                    .icon(
                                        gpui_component::Icon::new(IconName::Copy)
                                            .text_color(cx.theme().primary_foreground),
                                    )
                                    .on_click(cx.listener(|desk, _, _, cx| {
                                        if let Some(text) = desk.requests.result() {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                text.into(),
                                            ));
                                        }
                                    })),
                            )
                        }),
                )
            })
    }

    pub(super) fn resize_popup(&self, window: &mut Window, cx: &App) {
        if let Some(popup) = &self.popup {
            let value = self.requests.result().unwrap_or(self.requests.source());
            let height =
                popup_height(result_rows(value, cx), popup.source_rows).min(popup.max_height);
            window.resize(size(px(WIDTH), px(height as f32)));
        }
    }
}

async fn source(
    action: Action,
    selection: impl AsyncFnOnce() -> Result<String, String>,
    clipboard: impl FnOnce() -> Option<String>,
) -> Result<String, String> {
    match action {
        Action::Screenshot => Err("截图翻译需要先框选区域".into()),
        Action::Selection => selection().await,
        Action::Clipboard => clipboard()
            .filter(|text| !text.trim().is_empty())
            .ok_or_else(|| "剪贴板中没有文字，请先复制文字。".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, popup_height, should_read, source};

    #[test]
    fn screenshot_blocks_text_shortcuts_and_focused_popup_only_blocks_selection() {
        for action in [Action::Selection, Action::Clipboard] {
            assert!(!should_read(action, true, false));
            assert!(!should_read(action, true, true));
            assert!(should_read(action, false, false));
        }
        assert!(!should_read(Action::Selection, false, true));
        assert!(should_read(Action::Clipboard, false, true));
    }

    #[test]
    fn expanding_a_short_source_keeps_the_result_nearby() {
        let collapsed = popup_height(1, None);
        assert!(popup_height(1, Some(1)) <= collapsed + 52.);
    }

    #[test]
    fn popup_caps_source_and_result_independently_for_scrolling() {
        assert_eq!(popup_height(1, Some(1)), popup_height(2, None) + 44.);
        assert_eq!(popup_height(99, Some(50)), popup_height(13, Some(4)));
    }

    #[tokio::test]
    async fn clipboard_shortcut_uses_only_nonempty_clipboard_text() {
        for text in [None, Some("  "), Some("hello")] {
            let value = source(
                Action::Clipboard,
                async || panic!("selection read"),
                || text.map(String::from),
            )
            .await;
            assert_eq!(value.ok().as_deref(), text.filter(|s| !s.trim().is_empty()));
        }
    }

    #[tokio::test]
    async fn screenshot_never_reads_text_from_other_apps() {
        let result = source(
            Action::Screenshot,
            async || panic!("selection read"),
            || panic!("clipboard read"),
        )
        .await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn selection_never_reads_the_clipboard_even_on_failure() {
        for selected in [Ok("selection".to_owned()), Err("no selection".to_owned())] {
            let result = source(
                Action::Selection,
                async || selected.clone(),
                || panic!("clipboard read"),
            )
            .await;
            assert_eq!(result, selected);
        }
    }
}
