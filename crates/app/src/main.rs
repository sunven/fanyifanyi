mod history;
mod popup;
mod region;
mod request;
mod residency;
mod screenshot;
mod settings;
mod startup;
mod updater;
mod updates;

use std::{path::PathBuf, sync::Arc, time::Duration};

use fanyi_core::{
    Config, HistoryEngine, HistoryEntry, HistoryKind, HistoryProvider, HistoryStore, Translator,
    now_millis,
};
use fanyi_platform::hotkeys::Hotkeys;
use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, Disableable, Root, Sizable, Theme,
    button::{Button, ButtonVariants},
    input::{Input, InputState},
    menu::{DropdownMenu, PopupMenuItem},
    resizable::{h_resizable, resizable_panel, v_resizable},
};
use request::{Mode, Requests};

actions!(fanyi, [Submit, Quit, OpenSettings]);

struct AbortRequest(tokio::task::AbortHandle);

impl Drop for AbortRequest {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Clone)]
struct Services {
    dir: PathBuf,
    config: Entity<Config>,
    updates: Entity<updates::Updates>,
    hotkeys: Entity<Result<Hotkeys, String>>,
    history_changed: Entity<Option<String>>,
    screenshot: std::rc::Rc<std::cell::Cell<screenshot::Session>>,
    popup_window: std::rc::Rc<std::cell::Cell<Option<WindowHandle<Root>>>>,
    history: Arc<HistoryStore>,
    translator: Arc<Translator>,
    runtime: Arc<tokio::runtime::Runtime>,
}

impl Services {
    fn record(
        &self,
        kind: HistoryKind,
        source_text: String,
        translated_text: String,
        engine: HistoryEngine,
        cx: &mut App,
    ) {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let history = self.history.clone();
        let stored = self.runtime.spawn_blocking(move || {
            let now = now_millis()?;
            let sequence = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            history.record(
                HistoryEntry {
                    id: format!("gpui-{now}-{}-{sequence}", std::process::id()),
                    completed_at: now,
                    kind,
                    source_text,
                    translated_text,
                    engine,
                    favorite: false,
                },
                now,
            )
        });
        let changed = self.history_changed.clone();
        cx.spawn(async move |cx| {
            let error = stored.await.unwrap_or_else(|e| Err(e.to_string())).err();
            let _ = changed.update(cx, |last_error, cx| {
                *last_error = error;
                cx.notify();
            });
        })
        .detach();
    }
}

fn history_engine(provider: HistoryProvider, model: Option<&fanyi_core::Model>) -> HistoryEngine {
    let model = model.filter(|_| provider == HistoryProvider::Ai);
    HistoryEngine {
        model_id: model.map(|m| m.id.clone()),
        model_name: model.map(|m| m.name.clone()),
        provider,
    }
}

#[derive(Clone, Copy)]
enum Pane {
    Source,
    Result,
}

impl Pane {
    fn copy_text(self, requests: &Requests, composing: bool) -> Option<&str> {
        if composing {
            return None;
        }
        match self {
            Self::Source => Some(requests.source.as_str()),
            Self::Result => requests.result(),
        }
        .filter(|text| !text.is_empty())
    }
}

struct Desk {
    input: Entity<InputState>,
    output: Entity<InputState>,
    requests: Requests,
    debounce: Option<Task<()>>,
    running: Option<(AbortRequest, Task<()>)>,
    composing: bool,
    stopped: bool,
    error: Option<String>,
    services: Services,
    popup: Option<popup::Popup>,
    sidebar: Option<Entity<history::Sidebar>>,
    _input_changes: Subscription,
}

impl Desk {
    fn new(services: Services, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .multi_line(true)
                .placeholder("输入或粘贴文字")
        });
        input.update(cx, |state, cx| state.focus(window, cx));
        let output = cx.new(|cx| InputState::new(window, cx).multi_line(true));
        let _input_changes = cx.observe_in(&input, window, |view, _, window, cx| {
            view.sync_input(window, cx)
        });
        cx.observe(&services.history_changed, |_, _, cx| cx.notify())
            .detach();
        cx.observe(&services.hotkeys, |_, _, cx| cx.notify())
            .detach();
        cx.observe(&services.updates, |_, _, cx| cx.notify())
            .detach();
        cx.observe(&services.config, |_, _, cx| cx.notify())
            .detach();
        Self {
            input,
            output,
            requests: Requests::default(),
            debounce: None,
            running: None,
            composing: false,
            stopped: false,
            error: None,
            services,
            popup: None,
            sidebar: None,
            _input_changes,
        }
    }

    fn toggle_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar.take().is_none() {
            let panel = cx.new(|cx| {
                cx.observe(
                    &self.services.history_changed,
                    |sidebar: &mut history::Sidebar, _, cx| sidebar.reload(cx),
                )
                .detach();
                history::Sidebar::new(self.services.history.clone(), window, cx)
            });
            cx.subscribe_in(
                &panel,
                window,
                |desk, _, entry: &HistoryEntry, window, cx| {
                    desk.cancel();
                    desk.composing = false;
                    desk.stopped = false;
                    desk.error = None;
                    desk.requests.restore(
                        entry.source_text.clone(),
                        entry.translated_text.clone(),
                        entry.engine.provider.clone(),
                        entry.engine.model_id.clone(),
                    );
                    desk.input.update(cx, |input, cx| {
                        input.set_value(entry.source_text.clone(), window, cx)
                    });
                    desk.refresh_output(window, cx);
                    if window.viewport_size().width < px(620.) {
                        desk.sidebar = None;
                    }
                    cx.notify();
                },
            )
            .detach();
            self.sidebar = Some(panel);
        }
        cx.notify();
    }

    fn sync_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.popup.is_some() {
            return;
        }
        let (value, marked) = self.input.update(cx, |input, cx| {
            let marked = input.marked_text_range(window, cx).is_some();
            let text = input.text();
            // Cursor notifications also reach this observer. Compare the rope
            // in place and only make a String for new, committed text.
            let value =
                (!marked && text != self.requests.source.as_str()).then(|| text.to_string());
            (value, marked)
        });
        let was_composing = std::mem::replace(&mut self.composing, marked);
        if marked {
            if !was_composing {
                self.cancel();
                cx.notify();
            }
            return;
        }
        if value.is_some_and(|text| self.requests.edit(text)) || was_composing {
            self.cancel();
            self.stopped = false;
            self.error = None;
            self.refresh_output(window, cx);
            if !self.requests.source.trim().is_empty() && self.requests.result().is_none() {
                self.debounce = Some(cx.spawn_in(window, async move |view, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(500))
                        .await;
                    let _ =
                        cx.update(|window, cx| view.update(cx, |desk, cx| desk.start(window, cx)));
                }));
            }
            cx.notify();
        }
    }

    fn cancel(&mut self) {
        self.debounce.take();
        self.running.take();
        self.requests.active = None;
    }

    fn stop_request(&mut self, id: u64) -> bool {
        if !self.requests.is_active(id) {
            return false;
        }
        self.cancel();
        self.stopped = true;
        true
    }

    fn refresh_output(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.resize_popup(window);
        let value = self.requests.result().unwrap_or_default().to_owned();
        self.output.update(cx, |output, cx| {
            if output.value().as_ref() != value.as_str() {
                output.set_value(value, window, cx);
            }
        });
    }

    fn switch_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if self.requests.mode == mode {
            return;
        }
        self.cancel();
        self.requests.mode = mode;
        self.stopped = false;
        self.error = None;
        self.refresh_output(window, cx);
        self.start(window, cx);
        cx.notify();
    }

    fn switch_provider(
        &mut self,
        provider: HistoryProvider,
        model_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.provider(cx) == provider && self.requests.model_id == model_id {
            return;
        }
        self.cancel();
        self.requests.provider = Some(provider);
        self.requests.model_id = model_id;
        self.requests.translation = None;
        self.stopped = false;
        self.error = None;
        self.refresh_output(window, cx);
        self.start(window, cx);
        cx.notify();
    }

    fn provider(&self, cx: &App) -> HistoryProvider {
        self.requests
            .provider
            .clone()
            .unwrap_or_else(|| self.services.config.read(cx).translation_provider.clone())
    }

    fn pane_header(&self, pane: Pane, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (label, id) = match pane {
            Pane::Source => ("原文", "copy-source"),
            Pane::Result if self.requests.mode == Mode::Dictionary => ("词典结果", "copy-result"),
            Pane::Result => ("译文", "copy-result"),
        };
        let copy = Button::new(id)
            .small()
            .ghost()
            .label("复制")
            .disabled(pane.copy_text(&self.requests, self.composing).is_none())
            .on_click(cx.listener(move |desk, _, window, cx| {
                desk.sync_input(window, cx);
                if let Some(text) = pane.copy_text(&desk.requests, desk.composing) {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
                }
            }));
        gpui_component::h_flex()
            .justify_between()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(label)
            .child(copy)
    }

    fn provider_buttons(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        [
            HistoryProvider::Google,
            HistoryProvider::Microsoft,
            HistoryProvider::Ai,
        ]
        .into_iter()
        .map(|provider| {
            let selected = self.provider(cx) == provider;
            let button = Button::new(engine_label(&provider))
                .label(engine_label(&provider))
                .when(selected, |button| button.primary())
                .when(self.popup.is_some(), |button| button.small());
            let config = self.services.config.read(cx);
            if provider == HistoryProvider::Ai && config.models.len() > 1 {
                let view = cx.weak_entity();
                let config = self.services.config.clone();
                let current = self.requests.model_id.clone();
                return button
                    .dropdown_caret(true)
                    .dropdown_menu_with_anchor(Corner::BottomRight, move |mut menu, _, cx| {
                        let config = config.read(cx);
                        let id = current.as_ref().unwrap_or(&config.active_model_id);
                        for model in &config.models {
                            let view = view.clone();
                            let model_id = model.id.clone();
                            menu = menu.item(
                                PopupMenuItem::new(model.name.clone())
                                    .checked(selected && *id == model.id)
                                    .on_click(move |_, window, cx| {
                                        let _ = view.update(cx, |desk, cx| {
                                            desk.switch_provider(
                                                HistoryProvider::Ai,
                                                Some(model_id.clone()),
                                                window,
                                                cx,
                                            )
                                        });
                                    }),
                            );
                        }
                        menu.scrollable(true).max_w(px(300.))
                    })
                    .into_any_element();
            }
            let id = (provider == HistoryProvider::Ai).then(|| config.active_model_id.clone());
            button
                .on_click(cx.listener(move |desk, _, window, cx| {
                    desk.switch_provider(provider.clone(), id.clone(), window, cx)
                }))
                .into_any_element()
        })
        .collect()
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_input(window, cx);
        self.debounce.take();
        let Some(request) = self.requests.begin(
            self.composing,
            self.services.config.read(cx).translation_provider.clone(),
        ) else {
            return;
        };
        self.stopped = false;
        self.error = None;
        let provider = self.provider(cx);
        let model = self.requests.model(self.services.config.read(cx)).cloned();
        let dir = self.services.dir.clone();
        let translator = self.services.translator.clone();
        let sent = request.clone();
        let engine = history_engine(provider.clone(), model.as_ref());
        let task = self.services.runtime.spawn(async move {
            match sent.mode {
                Mode::Translation => {
                    translator
                        .translate(
                            &dir,
                            provider,
                            model.as_ref(),
                            &sent.source,
                            HistoryKind::Desk,
                        )
                        .await
                }
                Mode::Dictionary => translator.dictionary(sent.source.trim()).await,
            }
        });
        self.running = Some((
            AbortRequest(task.abort_handle()),
            cx.spawn_in(window, async move |view, cx| {
                let result = task
                    .await
                    .unwrap_or_else(|error| Err(format!("请求未完成：{error}")));
                let _ = cx.update(|window, cx| {
                    view.update(cx, |desk, cx| {
                        desk.sync_input(window, cx);
                        if !desk
                            .requests
                            .finish(&request, result.as_ref().ok().cloned())
                        {
                            return;
                        }
                        desk.running.take();
                        match result {
                            Ok(text) if request.mode == Mode::Translation => {
                                desk.services.record(
                                    HistoryKind::Desk,
                                    request.source,
                                    text,
                                    engine,
                                    cx,
                                );
                            }
                            Err(error) => desk.error = Some(error),
                            _ => {}
                        }
                        desk.refresh_output(window, cx);
                        cx.notify();
                    })
                });
            }),
        ));
        cx.notify();
    }
}

fn engine_label(provider: &HistoryProvider) -> &'static str {
    match provider {
        HistoryProvider::Google => "Google",
        HistoryProvider::Microsoft => "Microsoft",
        HistoryProvider::Ai => "AI",
    }
}

impl Render for Desk {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.popup.is_some() {
            return self.render_popup(cx).into_any_element();
        }
        let warnings = match self.services.hotkeys.read(cx) {
            Ok(keys) => keys.warnings.as_slice(),
            Err(error) => std::slice::from_ref(error),
        };
        let theme = cx.theme();
        let background = theme.background;
        let foreground = theme.foreground;
        let muted = theme.muted_foreground;
        let border = theme.border;
        let danger = theme.danger;
        let mode = self.requests.mode;
        let active_id = self.requests.active.as_ref().map(|request| request.id);
        let status = if self.composing {
            "正在输入"
        } else if self.requests.active.is_some() {
            "请求中…"
        } else if self.stopped {
            "已停止"
        } else if self.requests.result().is_some() {
            "已完成"
        } else {
            "⌘Enter 立即查询"
        };
        let narrow = window.viewport_size().width < px(620.);
        let history_only = self.sidebar.is_some() && narrow;
        let panes = if narrow || (self.sidebar.is_some() && window.viewport_size().width < px(875.))
        {
            v_resizable("vertical")
        } else {
            h_resizable("horizontal")
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(background)
            .text_color(foreground)
            .key_context("Desk")
            .when_some(
                self.services.updates.read(cx).available(),
                |desk, version| {
                    desk.child(
                        Button::new("new-version")
                            .ghost()
                            .label(format!("发现新版本 {version}，打开设置查看"))
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(OpenSettings), cx)
                            }),
                    )
                },
            )
            .on_action(cx.listener(|this, _: &Submit, window, cx| this.start(window, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .p_2()
                    .border_b_1()
                    .border_color(border)
                    .when(!narrow, |bar| bar.child(div().flex_1()))
                    .children(
                        [(Mode::Translation, "翻译"), (Mode::Dictionary, "词典")]
                            .into_iter()
                            .map(|(mode, label)| {
                                let mut button = Button::new(label).label(label);
                                if self.requests.mode == mode {
                                    button = button.primary();
                                }
                                button.on_click(cx.listener(move |desk, _, window, cx| {
                                    desk.switch_mode(mode, window, cx)
                                }))
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .justify_end()
                            .gap_1()
                            .child(Button::new("screenshot").ghost().label("截图").on_click(
                                cx.listener(|desk, _, _, cx| {
                                    screenshot::start(desk.services.clone(), cx)
                                }),
                            ))
                            .child(
                                Button::new("history")
                                    .ghost()
                                    .label(if self.sidebar.is_some() {
                                        "收起"
                                    } else {
                                        "历史"
                                    })
                                    .on_click(cx.listener(|desk, _, window, cx| {
                                        desk.toggle_history(window, cx)
                                    })),
                            )
                            .child(Button::new("settings").ghost().label("设置").on_click(
                                |_, window, cx| window.dispatch_action(Box::new(OpenSettings), cx),
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .children(self.sidebar.clone())
                    .when(!history_only, |body| {
                        body.child(
                            div().flex_1().min_w_0().child(
                                panes
                                    .child(
                                        resizable_panel().child(
                                            div()
                                                .size_full()
                                                .flex()
                                                .flex_col()
                                                .p_3()
                                                .gap_2()
                                                .child(self.pane_header(Pane::Source, cx))
                                                .child(
                                                    div().flex_1().min_h_0().child(
                                                        Input::new(&self.input)
                                                            .h_full()
                                                            .appearance(false),
                                                    ),
                                                ),
                                        ),
                                    )
                                    .child(
                                        resizable_panel().child(
                                            div()
                                                .size_full()
                                                .flex()
                                                .flex_col()
                                                .p_3()
                                                .gap_2()
                                                .child(self.pane_header(Pane::Result, cx))
                                                .child(
                                                    div().flex_1().min_h_0().child(
                                                        Input::new(&self.output)
                                                            .h_full()
                                                            .appearance(false)
                                                            .disabled(true),
                                                    ),
                                                ),
                                        ),
                                    ),
                            ),
                        )
                    }),
            )
            .child(
                div()
                    .id("desk-errors")
                    .max_h(px(48.))
                    .overflow_y_scroll()
                    .text_sm()
                    .text_color(danger)
                    .px_3()
                    .children(
                        self.error
                            .iter()
                            .chain(self.services.history_changed.read(cx).iter())
                            .chain(warnings.iter())
                            .map(|error| div().py_1().child(error.clone())),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .p_2()
                    .border_t_1()
                    .border_color(border)
                    .child(div().text_sm().text_color(muted).flex_1().child(format!(
                        "{} 字符 · {status}",
                        self.requests.source.chars().count()
                    )))
                    .when(mode == Mode::Translation, |bar| {
                        bar.children(self.provider_buttons(cx))
                    })
                    .when_some(active_id, |bar, id| {
                        bar.child(Button::new("stop").label("停止").on_click(cx.listener(
                            move |desk, _, _, cx| {
                                if desk.stop_request(id) {
                                    cx.notify();
                                }
                            },
                        )))
                    })
                    .child(
                        Button::new("submit")
                            .label(if self.error.is_some() {
                                "重试"
                            } else {
                                "查询"
                            })
                            .on_click(cx.listener(|desk, _, window, cx| desk.start(window, cx))),
                    ),
            )
            .into_any_element()
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("找不到用户目录")?);
    let isolated = std::env::var_os("FANYIFANYI_DATA_DIR").map(PathBuf::from);
    Application::new()
        .with_assets(gpui_component_assets::Assets)
        .run(move |cx| {
            gpui_component::init(cx);
            gpui_component::set_locale("zh-CN");
            cx.bind_keys([
                KeyBinding::new("cmd-enter", Submit, Some("Desk > Input")),
                KeyBinding::new("cmd-,", OpenSettings, None),
                KeyBinding::new("cmd-q", Quit, None),
            ]);
            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.set_menus(vec![Menu {
                name: "fanyifanyi".into(),
                items: vec![
                    MenuItem::action("设置…", OpenSettings),
                    MenuItem::separator(),
                    MenuItem::action("退出 fanyifanyi", Quit),
                ],
            }]);
            if let Err(error) = start(&home, isolated.as_deref(), cx) {
                show_startup_error(home, isolated, error, cx);
            }
        });
    Ok(())
}

fn start(
    home: &std::path::Path,
    isolated: Option<&std::path::Path>,
    cx: &mut App,
) -> Result<(), String> {
    let (dir, config, lock) = startup::startup(home, isolated)?;
    let translator = Arc::new(Translator::new().map_err(|error| error.to_string())?);
    let runtime = Arc::new(tokio::runtime::Runtime::new().map_err(|error| error.to_string())?);
    cx.set_global(lock);
    let (sender, events) = tokio::sync::mpsc::unbounded_channel();
    let hotkeys = cx.new(|_| {
        Hotkeys::register(&dir, move |action| {
            let _ = sender.send(action);
        })
    });
    cx.on_app_quit({
        let hotkeys = hotkeys.clone();
        move |cx| {
            hotkeys.update(cx, |keys, _| *keys = Err("应用正在退出".into()));
            async {}
        }
    })
    .detach();
    let services = Services {
        hotkeys,
        updates: cx.new(|cx| updates::Updates::new(&dir, runtime.clone(), cx)),
        history: Arc::new(HistoryStore::new(dir.join("history-v1.json"))),
        dir,
        config: cx.new(|_| config),
        history_changed: cx.new(|_| None),
        screenshot: Default::default(),
        popup_window: Default::default(),
        translator,
        runtime,
    };
    popup::listen(services.clone(), events, cx);
    settings::register(services.clone(), cx);
    let bounds = Bounds::centered(None, size(px(800.), px(560.)), cx);
    let result = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(380.), px(420.))),
            titlebar: Some(TitlebarOptions {
                title: Some("fanyifanyi".into()),
                ..Default::default()
            }),
            app_id: Some("com.fanyifanyi.app".into()),
            ..Default::default()
        },
        |window, cx| {
            Theme::sync_system_appearance(Some(window), cx);
            let desk = cx.new(|cx| {
                cx.observe_window_appearance(window, |_, window, cx| {
                    Theme::sync_system_appearance(Some(window), cx);
                })
                .detach();
                Desk::new(services, window, cx)
            });
            cx.new(|cx| Root::new(desk, window, cx))
        },
    );
    match result {
        Ok(main) => {
            residency::install(main, cx);
            cx.activate(true);
        }
        Err(error) => {
            eprintln!("无法打开主窗口：{error}");
            cx.quit();
        }
    }
    Ok(())
}

struct StartupError {
    home: PathBuf,
    isolated: Option<PathBuf>,
    error: String,
}

impl Render for StartupError {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .size_full()
            .overflow_hidden()
            .bg(theme.background)
            .text_color(theme.foreground)
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .child(div().text_lg().child("无法启动翻译翻译"))
            .child(
                div()
                    .id("startup-error")
                    .max_h(px(90.))
                    .overflow_y_scroll()
                    .child(self.error.clone()),
            )
            .child(
                div().text_sm().child(
                    "请退出其他正在运行的版本，再重试。如果问题仍然存在，请先备份本地数据。",
                ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .mt_auto()
                    .child(
                        Button::new("quit")
                            .label("退出")
                            .on_click(|_, _, cx| cx.quit()),
                    )
                    .child(
                        Button::new("retry")
                            .primary()
                            .label("重试")
                            .on_click(cx.listener(|view, _, window, cx| {
                                match start(&view.home, view.isolated.as_deref(), cx) {
                                    Ok(()) => window.remove_window(),
                                    Err(error) => {
                                        view.error = error;
                                        cx.notify();
                                    }
                                }
                            })),
                    ),
            )
    }
}

fn show_startup_error(home: PathBuf, isolated: Option<PathBuf>, error: String, cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(500.), px(245.)), cx);
    let result = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(bounds.size),
            titlebar: Some(TitlebarOptions {
                title: Some("fanyifanyi".into()),
                ..Default::default()
            }),
            ..Default::default()
        },
        |window, cx| {
            Theme::sync_system_appearance(Some(window), cx);
            cx.new(|cx| {
                let error = cx.new(|_| StartupError {
                    home,
                    isolated,
                    error,
                });
                Root::new(error, window, cx)
            })
        },
    );
    if result.is_ok() {
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    } else {
        eprintln!("无法打开启动错误窗口");
        cx.quit();
    }
}

#[cfg(test)]
mod tests {
    use super::{HistoryProvider, Mode, Pane, Requests};

    #[test]
    fn copy_uses_the_selected_pane_and_current_page_after_restoring_history() {
        let mut requests = Requests::default();
        assert_eq!(Pane::Source.copy_text(&requests, false), None);
        requests.restore(
            "  spring\n".into(),
            "春天".into(),
            HistoryProvider::Google,
            None,
        );
        assert_eq!(Pane::Source.copy_text(&requests, false), Some("  spring\n"));
        assert_eq!(Pane::Result.copy_text(&requests, false), Some("春天"));
        assert_eq!(Pane::Source.copy_text(&requests, true), None);
        assert_eq!(Pane::Result.copy_text(&requests, true), None);
        requests.mode = Mode::Dictionary;
        assert_eq!(Pane::Result.copy_text(&requests, false), None);
        requests.dictionary = Some("春天，弹簧".into());
        assert_eq!(Pane::Result.copy_text(&requests, false), Some("春天，弹簧"));
        requests.edit("新词".into());
        assert_eq!(Pane::Result.copy_text(&requests, false), None);
    }
}
