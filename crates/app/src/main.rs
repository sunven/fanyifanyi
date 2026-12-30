mod dictionary;
mod history;
mod popup;
mod region;
mod request;
mod residency;
mod screenshot;
mod settings;
mod startup;
mod ui;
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
    ActiveTheme, Disableable, IconName, Root, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputState},
    menu::{DropdownMenu, PopupMenuItem},
    resizable::{h_resizable, resizable_panel, v_resizable},
    v_flex,
};
use request::{Completion, Mode, Requests};

actions!(fanyi, [Submit, Quit, OpenSettings, ShowMainWindow]);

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

fn source_hint(mode: Mode) -> &'static str {
    match mode {
        Mode::Translation => "输入或粘贴中英文",
        Mode::Dictionary => "输入英文单词",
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
                .placeholder(source_hint(Mode::Translation))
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
                        input.set_placeholder(source_hint(Mode::Translation), window, cx);
                        input.set_value(entry.source_text.clone(), window, cx)
                    });
                    desk.refresh_output(window, cx);
                    if window.viewport_size().width < ui::TWO_PANES {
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
        self.resize_popup(window, cx);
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
        self.input.update(cx, |input, cx| {
            input.set_placeholder(source_hint(mode), window, cx)
        });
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

    fn pane(&self, pane: Pane, compact: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (label, id) = match pane {
            Pane::Source if self.requests.mode == Mode::Dictionary => ("单词", "copy-source"),
            Pane::Source => ("原文", "copy-source"),
            Pane::Result if self.requests.mode == Mode::Dictionary => ("释义", "copy-result"),
            Pane::Result => ("译文", "copy-result"),
        };
        let copy = Button::new(id)
            .small()
            .ghost()
            .compact()
            .icon(IconName::Copy)
            .label("复制")
            .tooltip(format!("复制{label}"))
            .disabled(pane.copy_text(&self.requests, self.composing).is_none())
            .on_click(cx.listener(move |desk, _, window, cx| {
                desk.sync_input(window, cx);
                if let Some(text) = pane.copy_text(&desk.requests, desk.composing) {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
                }
            }));
        let source = matches!(pane, Pane::Source);
        let state = if source { &self.input } else { &self.output };
        let reading = (!source && self.requests.mode == Mode::Dictionary)
            .then(|| {
                self.requests
                    .dictionary
                    .as_ref()
                    .and_then(fanyi_core::DictionaryResult::entry)
                    .map(|entry| dictionary::render(entry, window, cx))
            })
            .flatten();
        let content = match reading {
            Some(reading) => reading.into_any_element(),
            None => Input::new(state)
                .h_full()
                .appearance(false)
                .p_0()
                .text_size(px(17.))
                .line_height(px(28.))
                .disabled(!source)
                .into_any_element(),
        };
        v_flex()
            .size_full()
            .p_5()
            .gap_3()
            .when(compact, |pane| pane.p_4().gap_2())
            .when(!source, |pane| pane.bg(cx.theme().sidebar))
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .font_medium()
                            .text_color(cx.theme().secondary_foreground)
                            .child(label),
                    )
                    .child(copy),
            )
            .child(div().flex_1().min_h_0().min_w_0().child(content))
    }

    fn providers(&self, cx: &Context<Self>) -> Div {
        ui::segments(cx).children(
            [
                HistoryProvider::Google,
                HistoryProvider::Microsoft,
                HistoryProvider::Ai,
            ]
            .into_iter()
            .map(|provider| {
                let selected = self.provider(cx) == provider;
                let label = engine_label(&provider);
                let button = ui::segment(label, label, selected, cx).px_2();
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
            }),
        )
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
                Mode::Translation => translator
                    .translate(
                        &dir,
                        provider,
                        model.as_ref(),
                        &sent.source,
                        HistoryKind::Desk,
                    )
                    .await
                    .map(Completion::Translation),
                Mode::Dictionary => translator
                    .dictionary(sent.source.trim())
                    .await
                    .map(Completion::Dictionary),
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
                            Ok(Completion::Translation(text)) => {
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

impl Desk {
    fn toolbar(&self, narrow: bool, cx: &Context<Self>) -> Div {
        let modes =
            [(Mode::Translation, "翻译"), (Mode::Dictionary, "词典")].map(|(mode, label)| {
                ui::segment(label, label, self.requests.mode == mode, cx)
                    .w(px(72.))
                    .h_7()
                    .on_click(
                        cx.listener(move |desk, _, window, cx| desk.switch_mode(mode, window, cx)),
                    )
            });
        let tool = |id, icon: IconName, label: &'static str| {
            Button::new(id)
                .ghost()
                .compact()
                .tooltip(label)
                .px_2()
                .h_8()
                .child(
                    h_flex()
                        .gap_2()
                        .text_sm()
                        .text_color(cx.theme().secondary_foreground)
                        .child(gpui_component::Icon::new(icon).size_4())
                        .when(!narrow, |row| row.child(label)),
                )
        };
        let history = if self.sidebar.is_some() {
            tool("history", IconName::PanelLeftClose, "收起历史").bg(cx.theme().muted)
        } else {
            tool("history", IconName::PanelLeft, "历史")
        };
        h_flex()
            .h(px(56.))
            .flex_shrink_0()
            .gap_2()
            .px_4()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(ui::segments(cx).children(modes))
            .child(div().flex_1())
            .child(
                tool("screenshot", IconName::Inspector, "截图翻译").on_click(
                    cx.listener(|desk, _, _, cx| screenshot::start(desk.services.clone(), cx)),
                ),
            )
            .child(
                history
                    .on_click(cx.listener(|desk, _, window, cx| desk.toggle_history(window, cx))),
            )
            .child(
                tool("settings", IconName::Settings, "设置")
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(OpenSettings), cx)),
            )
    }

    fn footer(&self, narrow: bool, cx: &Context<Self>) -> Div {
        let translation = self.requests.mode == Mode::Translation;
        let status = if self.composing {
            "正在输入"
        } else if self.requests.active.is_some() {
            if translation {
                "正在翻译…"
            } else {
                "正在查词…"
            }
        } else if self.stopped {
            "已停止"
        } else if self.error.is_some() {
            "查询失败"
        } else if self.requests.result().is_some() {
            "已完成"
        } else if translation {
            "输入后自动翻译"
        } else {
            "输入后自动查词"
        };
        let info = || {
            h_flex()
                .gap_2()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(
                    div()
                        .font(ui::numeric_font(cx))
                        .child(format!("{} 个字符", self.requests.source.chars().count())),
                )
                .child(div().h_3().w_px().bg(cx.theme().input))
                .child(status)
        };
        let action = if let Some(request) = &self.requests.active {
            let id = request.id;
            Button::new("stop")
                .label("停止")
                .on_click(cx.listener(move |desk, _, _, cx| {
                    if desk.stop_request(id) {
                        cx.notify();
                    }
                }))
        } else {
            let label = if self.error.is_some() || self.stopped {
                "重试"
            } else if translation {
                "翻译"
            } else {
                "查词"
            };
            let disabled = !self.requests.can_begin(self.composing);
            let submit = if disabled {
                Button::new("submit")
                    .disabled(true)
                    .child(div().text_color(cx.theme().muted_foreground).child(label))
                    .child(ui::keycap("⌘ ↩", cx))
            } else {
                ui::primary("submit", label, cx).child(ui::primary_keycap("⌘ ↩", cx))
            };
            submit.on_click(cx.listener(|desk, _, window, cx| desk.start(window, cx)))
        };
        let stacked = narrow && translation;
        v_flex()
            .flex_shrink_0()
            .gap_2()
            .px_4()
            .py_3()
            .border_t_1()
            .border_color(cx.theme().border)
            .when(stacked, |bar| bar.child(info()))
            .child(
                h_flex()
                    .gap_3()
                    .when(!stacked, |bar| bar.child(info()))
                    .when(stacked, |bar| bar.child(self.providers(cx)))
                    .child(div().flex_1())
                    .when(translation && !stacked, |bar| bar.child(self.providers(cx)))
                    .child(action.small().h_8().min_w(px(96.))),
            )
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
        let errors = self
            .error
            .iter()
            .chain(self.services.history_changed.read(cx).iter())
            .chain(warnings.iter())
            .map(|error| div().py_1().child(error.clone()))
            .collect::<Vec<_>>();
        let width = window.viewport_size().width;
        let narrow = width < ui::TWO_PANES;
        let history_only = self.sidebar.is_some() && narrow;
        let stacked =
            narrow || (self.sidebar.is_some() && width < ui::TWO_PANES + ui::SIDEBAR_WIDTH);
        let panes = if stacked {
            v_resizable("vertical")
        } else {
            h_resizable("horizontal")
        };
        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .key_context("Desk")
            .when_some(
                self.services.updates.read(cx).available(),
                |desk, version| {
                    desk.child(
                        Button::new("new-version")
                            .small()
                            .ghost()
                            .label(format!("新版本 {version}，在设置中查看"))
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(OpenSettings), cx)
                            }),
                    )
                },
            )
            .on_action(cx.listener(|this, _: &Submit, window, cx| this.start(window, cx)))
            .child(self.toolbar(narrow, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .children(self.sidebar.clone())
                    .when(!history_only, |body| {
                        body.child(div().flex_1().min_w_0().child(panes.children(
                            [Pane::Source, Pane::Result].map(|pane| {
                                let panel = resizable_panel();
                                let panel = if stacked {
                                    panel
                                } else {
                                    panel.size_range(px(160.)..Pixels::MAX)
                                };
                                panel.child(self.pane(pane, stacked, window, cx))
                            }),
                        )))
                    }),
            )
            .child(
                div()
                    .id("desk-errors")
                    .max_h(px(48.))
                    .overflow_y_scroll()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .px_4()
                    .children(errors),
            )
            .when(!history_only || self.requests.active.is_some(), |desk| {
                desk.child(self.footer(narrow, cx))
            })
            .into_any_element()
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("找不到用户目录")?);
    let isolated = std::env::var_os("FANYIFANYI_DATA_DIR").map(PathBuf::from);
    let app = Application::new().with_assets(gpui_component_assets::Assets);
    app.on_reopen(residency::show_main);
    app.run(move |cx| {
        gpui_component::init(cx);
        gpui_component::set_locale("zh-CN");
        cx.bind_keys([
            KeyBinding::new("cmd-enter", Submit, Some("Desk > Input")),
            KeyBinding::new("cmd-,", OpenSettings, None),
            KeyBinding::new("cmd-q", Quit, None),
        ]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &ShowMainWindow, cx| residency::show_main(cx));
        cx.set_menus(vec![Menu {
            name: "fanyifanyi".into(),
            items: vec![
                MenuItem::action("显示主窗口", ShowMainWindow),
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
            ui::sync_theme(window, cx);
            let desk = cx.new(|cx| {
                cx.observe_window_appearance(window, |_, window, cx| {
                    ui::sync_theme(window, cx);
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
            .p_6()
            .child(
                h_flex()
                    .gap_2()
                    .text_lg()
                    .font_medium()
                    .child(IconName::TriangleAlert)
                    .child("翻译翻译无法启动"),
            )
            .child(
                div()
                    .id("startup-error")
                    .max_h(px(88.))
                    .text_sm()
                    .text_color(theme.danger)
                    .overflow_y_scroll()
                    .child(self.error.clone()),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("请退出其他版本后重试。若仍无法启动，请先备份本地数据。"),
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
                    .child(ui::primary("retry", "重试", cx).on_click(cx.listener(
                        |view, _, window, cx| match start(&view.home, view.isolated.as_deref(), cx)
                        {
                            Ok(()) => window.remove_window(),
                            Err(error) => {
                                view.error = error;
                                cx.notify();
                            }
                        },
                    ))),
            )
    }
}

fn show_startup_error(home: PathBuf, isolated: Option<PathBuf>, error: String, cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(500.), px(248.)), cx);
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
            ui::sync_theme(window, cx);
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
    use super::{Completion, HistoryProvider, Mode, Pane, Requests};
    use fanyi_core::{DictionaryEntry, DictionaryResult, DictionarySense};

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
        let pending = requests.begin(false, HistoryProvider::Google).unwrap();
        let dictionary = DictionaryResult::from_entry(DictionaryEntry {
            word: "spring".into(),
            senses: vec![DictionarySense {
                part_of_speech: Some("n.".into()),
                meaning: "春天，弹簧\n\n短语\n仍是释义".into(),
            }],
            ..Default::default()
        });
        let copy = dictionary.plain_text().to_owned();
        assert!(requests.finish(&pending, Some(Completion::Dictionary(dictionary))));
        assert_eq!(Pane::Source.copy_text(&requests, false), Some("  spring\n"));
        assert_eq!(
            Pane::Result.copy_text(&requests, false),
            Some(copy.as_str())
        );
        requests.mode = Mode::Translation;
        assert_eq!(Pane::Result.copy_text(&requests, false), Some("春天"));
        requests.mode = Mode::Dictionary;
        assert_eq!(
            Pane::Result.copy_text(&requests, false),
            Some(copy.as_str())
        );
        requests.edit("新词".into());
        assert_eq!(Pane::Result.copy_text(&requests, false), None);
    }
}
