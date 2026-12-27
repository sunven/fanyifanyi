use super::*;
use fanyi_core::{Model, model_api_key};
use fanyi_platform::hotkeys::{Action, Shortcut, current_digit};
use gpui_component::switch::Switch;
use gpui_component::{Disableable, Sizable, StyledExt, h_flex, input::InputEvent, v_flex};
use std::{cell::Cell, path::Path};

pub(super) fn register(services: Services, cx: &mut App) {
    let existing = Cell::new(None::<WindowHandle<Root>>);
    cx.on_action(move |_: &OpenSettings, cx| {
        let services = services.clone();
        if let Some(handle) = existing.get() {
            if cx.active_window() == Some(handle.into()) {
                return;
            }
            if handle
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
            {
                return;
            }
        }
        let bounds = Bounds::centered(None, size(px(540.), px(480.)), cx);
        let result = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(480.), px(400.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("设置".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                let settings = cx.new(|cx| {
                    cx.observe_window_activation(window, |this: &mut Settings, window, cx| {
                        if !window.is_window_active()
                            && let Some(binding) = &mut this.binding
                        {
                            binding.recording = None;
                            this.message = None;
                            cx.notify();
                        }
                    })
                    .detach();
                    Settings {
                        binding: None,
                        services,
                        editor: None,
                        confirm: None,
                        message: None,
                    }
                });
                cx.new(|cx| Root::new(settings, window, cx))
            },
        );
        match result {
            Ok(handle) => existing.set(Some(handle)),
            Err(error) => eprintln!("无法打开设置：{error}"),
        }
    });
}

struct Editor {
    id: String,
    name: Entity<InputState>,
    url: Entity<InputState>,
    model: Entity<InputState>,
    key: Entity<InputState>,
    running: Option<(AbortRequest, Task<()>)>,
}

impl Editor {
    fn draft(&self, cx: &App) -> (Model, String) {
        (
            Model {
                id: self.id.clone(),
                name: self.name.read(cx).value().trim().into(),
                base_url: self.url.read(cx).value().trim().into(),
                model: self.model.read(cx).value().trim().into(),
            },
            self.key.read(cx).value().trim().into(),
        )
    }
}

enum Confirm {
    Reset,
    Delete(Model),
}

struct Settings {
    services: Services,
    binding: Option<Binding>,
    editor: Option<Editor>,
    confirm: Option<Confirm>,
    message: Option<Result<&'static str, String>>,
}

impl Settings {
    fn change(
        &mut self,
        cx: &mut Context<Self>,
        save: impl FnOnce(&mut Config, &Path) -> Result<(), String>,
    ) {
        let result = self.services.config.update(cx, |config, cx| {
            save(config, &self.services.dir)?;
            cx.notify();
            Ok(())
        });
        if result.is_ok() {
            self.editor = None;
            self.confirm = None;
        }
        self.message = Some(result.map(|_| "已保存"));
        cx.notify();
    }

    fn edit(&mut self, model: Option<&Model>, window: &mut Window, cx: &mut Context<Self>) {
        let key = match model
            .map(|m| model_api_key(&self.services.dir, m))
            .transpose()
        {
            Ok(value) => value.unwrap_or_default(),
            Err(error) => {
                self.message = Some(Err(error));
                cx.notify();
                return;
            }
        };
        let mut field = |value: &str, masked| {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(value.to_string())
                    .masked(masked)
            });
            cx.subscribe(&input, |view, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    if let Some(editor) = &mut view.editor {
                        editor.running.take();
                    }
                    view.message = None;
                    cx.notify();
                }
            })
            .detach();
            input
        };
        let editor = Editor {
            id: model.map(|m| m.id.clone()).unwrap_or_default(),
            name: field(model.map_or("", |m| &m.name), false),
            url: field(
                model.map_or("https://api.openai.com/v1", |m| &m.base_url),
                false,
            ),
            model: field(model.map_or("gpt-4o-mini", |m| &m.model), false),
            key: field(&key, true),
            running: None,
        };
        editor.name.update(cx, |input, cx| input.focus(window, cx));
        self.editor = Some(editor);
        self.message = None;
        cx.notify();
    }

    fn test(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let (draft, key) = editor.draft(cx);
        let translator = self.services.translator.clone();
        let task = self.services.runtime.spawn(async move {
            translator
                .test_model(&draft.base_url, &draft.model, &key)
                .await
        });
        self.message = None;
        editor.running = Some((
            AbortRequest(task.abort_handle()),
            cx.spawn(async move |view, cx| {
                let result = task.await.unwrap_or_else(|_| Err("测试未完成".into()));
                let _ = view.update(cx, |this, cx| {
                    if let Some(editor) = &mut this.editor {
                        editor.running.take();
                        this.message = Some(result.map(|_| "连接成功"));
                        cx.notify();
                    }
                });
            }),
        ));
        cx.notify();
    }

    fn form(&self, editor: &Editor, cx: &Context<Self>) -> impl IntoElement + use<> {
        let busy = editor.running.is_some();
        let fields = [
            ("显示名称", &editor.name),
            ("API Base URL", &editor.url),
            ("模型标识", &editor.model),
            ("API Key", &editor.key),
        ];
        v_flex()
            .gap_4()
            .child(div().font_semibold().child(if editor.id.is_empty() {
                "添加模型"
            } else {
                "编辑模型"
            }))
            .children(fields.map(|(label, input)| {
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .w(px(110.))
                            .text_color(cx.theme().muted_foreground)
                            .child(label),
                    )
                    .child(div().flex_1().min_w_0().child(
                        Input::new(input).when(label == "API Key", |input| input.mask_toggle()),
                    ))
            }))
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("测试会向上方地址发送固定测试语句。清空 API Key 并保存会删除已有密钥。"),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("test")
                            .label(if busy { "测试中…" } else { "测试连接" })
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| this.test(cx))),
                    )
                    .child(div().flex_1())
                    .child(self.cancel(cx))
                    .child(
                        Button::new("save")
                            .primary()
                            .label("保存")
                            .on_click(cx.listener(|this, _, _, cx| {
                                let Some(editor) = &this.editor else { return };
                                let (draft, key) = editor.draft(cx);
                                this.change(cx, |config, dir| {
                                    config.save_model(dir, draft, &key).map(|_| ())
                                });
                            })),
                    ),
            )
    }

    fn cancel(&self, cx: &Context<Self>) -> Button {
        Button::new("cancel")
            .label("取消")
            .on_click(cx.listener(|this, _, _, cx| {
                this.confirm = None;
                this.editor = None;
                this.binding = None;
                this.message = None;
                cx.notify();
            }))
    }

    fn confirmation(&self, confirm: &Confirm, cx: &Context<Self>) -> impl IntoElement + use<> {
        let label = match confirm {
            Confirm::Delete(model) => format!("删除「{}」和对应的 API Key？", model.name),
            Confirm::Reset => "重置默认引擎并移除所有自定义模型和对应的 API Key？".into(),
        };
        v_flex().gap_4().child(label).child(
            h_flex().justify_end().gap_2().child(self.cancel(cx)).child(
                Button::new("confirm")
                    .danger()
                    .label("确认")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(action) = this.confirm.take() {
                            this.change(cx, |config, dir| match action {
                                Confirm::Delete(model) => config.delete_model(dir, &model.id),
                                Confirm::Reset => config.reset(dir),
                            });
                        }
                    })),
            ),
        )
    }

    fn catalog(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let config = self.services.config.read(cx);
        let providers = [
            HistoryProvider::Google,
            HistoryProvider::Microsoft,
            HistoryProvider::Ai,
        ]
        .map(|provider| {
            let label = engine_label(&provider);
            Button::new(label)
                .label(label)
                .when(config.translation_provider == provider, |b| b.primary())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change(cx, |cfg, dir| cfg.set_provider(dir, provider.clone()))
                }))
        });
        let models = config.models.iter().map(|model| {
            let active = model.id == config.active_model_id;
            let id = model.id.clone();
            let edit = model.clone();
            let delete = model.clone();
            h_flex()
                .id(SharedString::from(model.id.clone()))
                .gap_1()
                .py_2()
                .border_b_1()
                .border_color(cx.theme().border)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().child(model.name.clone()))
                        .child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(model.model.clone()),
                        ),
                )
                .child(
                    Button::new("active")
                        .small()
                        .label(if active {
                            "当前模型"
                        } else {
                            "设为当前"
                        })
                        .disabled(active)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.change(cx, |cfg, dir| cfg.set_active_model(dir, &id))
                        })),
                )
                .child(Button::new("edit").small().ghost().label("编辑").on_click(
                    cx.listener(move |this, _, window, cx| this.edit(Some(&edit), window, cx)),
                ))
                .child(
                    Button::new("delete")
                        .small()
                        .ghost()
                        .label("删除")
                        .disabled(config.models.len() <= 1)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.confirm = Some(Confirm::Delete(delete.clone()));
                            this.message = None;
                            cx.notify();
                        })),
                )
        });
        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().font_semibold().child("默认引擎"))
                    .children(providers),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("更改后从下一段原文开始使用，当前译文会保留。"),
            )
            .child(
                h_flex()
                    .pt_3()
                    .justify_between()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(div().font_semibold().child("AI 模型"))
                    .child(
                        Button::new("add").small().label("添加模型").on_click(
                            cx.listener(|this, _, window, cx| this.edit(None, window, cx)),
                        ),
                    ),
            )
            .children(models)
            .child(
                h_flex().child(
                    Button::new("reset")
                        .small()
                        .ghost()
                        .label("恢复默认引擎与模型")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = Some(Confirm::Reset);
                            this.message = None;
                            cx.notify();
                        })),
                ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .pt_3()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(div().flex_1().font_semibold().child("全局快捷键"))
                    .children(
                        [Action::Selection, Action::Clipboard, Action::Screenshot].map(|action| {
                            Button::new(action.name())
                                .small()
                                .label(action.name())
                                .disabled(self.services.hotkeys.read(cx).is_err())
                                .on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.edit_shortcut(action, cx)
                                    }),
                                )
                        }),
                    ),
            )
            .child(self.services.updates.clone())
    }
}

impl Render for Settings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if let Some(binding) = &self.binding {
            self.binding_form(binding, cx).into_any_element()
        } else if let Some(editor) = &self.editor {
            self.form(editor, cx).into_any_element()
        } else if let Some(confirm) = &self.confirm {
            self.confirmation(confirm, cx).into_any_element()
        } else {
            self.catalog(cx).into_any_element()
        };
        v_flex()
            .size_full()
            .text_sm()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                div()
                    .id("settings-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_5()
                    .child(body),
            )
            .when_some(self.message.as_ref(), |panel, message| {
                let (color, text) = match message {
                    Ok(text) => (cx.theme().foreground, text.to_string()),
                    Err(error) => (cx.theme().danger, error.clone()),
                };
                panel.child(div().px_5().py_2().text_color(color).child(text))
            })
    }
}

fn shortcut(stroke: &Keystroke, digit: Option<(u8, bool)>) -> Option<String> {
    let m = stroke.modifiers;
    let (key, shift) = match digit {
        Some((number, shift)) => (number.to_string(), shift),
        None => (stroke.key.to_ascii_uppercase(), m.shift),
    };
    let valid = matches!(key.as_bytes(), [b'A'..=b'Z' | b'0'..=b'9'] | [b'F', b'1'..=b'9'] | [b'F', b'1', b'0'..=b'9'] | [b'F', b'2', b'0'..=b'4']);
    if !valid || !(m.control || m.alt || m.platform) {
        return None;
    }
    let mut parts = Vec::new();
    for (active, label) in [
        (m.control, "Ctrl"),
        (m.alt, "Alt"),
        (shift, "Shift"),
        (m.platform, "Super"),
    ] {
        if active {
            parts.push(label);
        }
    }
    parts.push(&key);
    Some(parts.join("+"))
}

fn display_key(key: &str) -> String {
    key.replace("Ctrl", "Control")
        .replace("Alt", "Option")
        .replace("Super", "Command")
}

struct Binding {
    action: Action,
    draft: Shortcut,
    recording: Option<Subscription>,
}

impl Settings {
    fn edit_shortcut(&mut self, action: Action, cx: &mut Context<Self>) {
        let Ok(hotkeys) = self.services.hotkeys.read(cx) else {
            return;
        };
        self.message = None;
        let draft = hotkeys.settings(action).unwrap_or_else(|error| {
            self.message = Some(Err(error));
            Shortcut {
                enabled: false,
                shortcut: action.default_shortcut().into(),
            }
        });
        self.binding = Some(Binding {
            action,
            draft,
            recording: None,
        });
        cx.notify();
    }

    fn record(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = window.window_handle();
        let view = cx.weak_entity();
        self.message = None;
        let binding = self.binding.as_mut().unwrap();
        binding.recording = Some(cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != target {
                return;
            }
            cx.stop_propagation();
            let _ = view.update(cx, |this, cx| {
                let Some(binding) = this.binding.as_mut() else {
                    return;
                };
                this.message = None;
                if event.keystroke.key == "escape" {
                    binding.recording = None;
                } else if let Some(key) = shortcut(&event.keystroke, current_digit()) {
                    binding.draft.shortcut = key;
                    binding.recording = None;
                } else {
                    this.message = Some(Err(
                        "请用 Control、Option 或 Command 搭配字母、数字或功能键。".into(),
                    ));
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn binding_form(&self, binding: &Binding, cx: &Context<Self>) -> impl IntoElement + use<> {
        let recording = binding.recording.is_some();
        let action = binding.action;
        v_flex()
            .gap_4()
            .child(
                h_flex()
                    .justify_between()
                    .child(div().font_semibold().child(action.name()))
                    .child(
                        Switch::new("enabled")
                            .checked(binding.draft.enabled)
                            .on_click(cx.listener(|this, enabled: &bool, _, cx| {
                                let binding = this.binding.as_mut().unwrap();
                                binding.recording = None;
                                binding.draft.enabled = *enabled;
                                this.message = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(match action {
                        Action::Screenshot => "仅在本机识别框选区域中的英文，需要屏幕录制权限。",
                        Action::Selection => "读取其他应用中的选中文字，需要辅助功能权限。",
                        Action::Clipboard => "仅在按下快捷键时读取剪贴板中的文字。",
                    }),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(if recording {
                        "请按组合键，Esc 取消".to_string()
                    } else {
                        display_key(&binding.draft.shortcut)
                    }))
                    .child(
                        Button::new("record")
                            .label(if recording {
                                "录制中…"
                            } else {
                                "录制快捷键"
                            })
                            .disabled(recording)
                            .on_click(cx.listener(|this, _, window, cx| this.record(window, cx))),
                    )
                    .child(
                        Button::new("default")
                            .ghost()
                            .label("恢复默认")
                            .disabled(recording)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.binding.as_mut().unwrap().draft.shortcut =
                                    action.default_shortcut().into();
                                this.message = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex().justify_end().gap_2().child(self.cancel(cx)).child(
                    Button::new("save")
                        .primary()
                        .label("保存")
                        .disabled(recording)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let draft = this.binding.as_ref().unwrap().draft.clone();
                            let result = this.services.hotkeys.update(cx, |keys, cx| {
                                keys.as_mut()
                                    .map_err(|error| error.clone())?
                                    .set(action, draft)?;
                                cx.notify();
                                Ok(())
                            });
                            if result.is_ok() {
                                this.binding = None;
                            }
                            this.message = Some(result.map(|_| "快捷键已保存"));
                            cx.notify();
                        })),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Keystroke, shortcut};

    #[test]
    fn records_shifted_digits_even_when_gpui_reports_a_symbol_without_shift() {
        let stroke = Keystroke::parse("ctrl-alt-cmd-@").unwrap();
        assert_eq!(
            shortcut(&stroke, Some((2, true))).as_deref(),
            Some("Ctrl+Alt+Shift+Super+2")
        );
        assert_eq!(
            shortcut(&Keystroke::parse("cmd-2").unwrap(), Some((2, false))).as_deref(),
            Some("Super+2")
        );
        assert!(shortcut(&Keystroke::parse("@").unwrap(), Some((2, true))).is_none());
        assert!(shortcut(&stroke, None).is_none());
    }

    #[test]
    fn records_keys_in_the_legacy_format() {
        for (input, expected) in [
            ("ctrl-alt-d", "Ctrl+Alt+D"),
            ("cmd-shift-2", "Shift+Super+2"),
            ("alt-f24", "Alt+F24"),
            ("ctrl-alt-shift-cmd-y", "Ctrl+Alt+Shift+Super+Y"),
        ] {
            assert_eq!(
                shortcut(&Keystroke::parse(input).unwrap(), None).as_deref(),
                Some(expected)
            );
        }
        for invalid in [
            "a", "shift-x", "cmd-tab", "ctrl-f25", "alt-f0", "alt-f01", "cmd-;",
        ] {
            assert!(shortcut(&Keystroke::parse(invalid).unwrap(), None).is_none());
        }
    }
}
