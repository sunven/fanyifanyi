use crate::ui;
use std::{ops::Range, sync::Arc};

use fanyi_core::{HistoryEntry, HistoryKind, HistorySnapshot, HistoryStore, now_millis};
use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, Disableable, Icon, IconName, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState},
    switch::Switch,
    v_flex,
};

pub(super) struct Sidebar {
    history: Arc<HistoryStore>,
    snapshot: Option<HistorySnapshot>,
    search: Entity<InputState>,
    _search_changes: Subscription,
    favorites: bool,
    selected: Option<String>,
    busy: bool,
    refresh_pending: bool,
    confirm_clear: bool,
    error: Option<String>,
}

impl EventEmitter<HistoryEntry> for Sidebar {}

impl Sidebar {
    pub(super) fn new(
        history: Arc<HistoryStore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("搜索原文或译文"));
        let changes = cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let mut sidebar = Self {
            history,
            snapshot: None,
            search,
            _search_changes: changes,
            favorites: false,
            selected: None,
            busy: false,
            refresh_pending: false,
            confirm_clear: false,
            error: None,
        };
        sidebar.reload(cx);
        sidebar
    }

    pub(super) fn reload(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            self.refresh_pending = true;
        } else {
            self.run(|store| store.get(now_millis()?), cx);
        }
    }

    fn run(
        &mut self,
        operation: impl FnOnce(&HistoryStore) -> Result<HistorySnapshot, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        let store = self.history.clone();
        let task = cx
            .background_executor()
            .spawn(async move { operation(&store) });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |sidebar, cx| {
                sidebar.busy = false;
                match result {
                    Ok(snapshot) => {
                        sidebar.snapshot = Some(snapshot);
                        sidebar.confirm_clear = false;
                    }
                    Err(error) => sidebar.error = Some(error),
                }
                if std::mem::take(&mut sidebar.refresh_pending) {
                    sidebar.reload(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn row(&self, entry: &HistoryEntry, cx: &Context<Self>) -> impl IntoElement + use<> {
        let muted = cx.theme().muted_foreground;
        let hover = cx.theme().muted;
        let accent = cx.theme().primary;
        let selected = self.selected.as_ref() == Some(&entry.id);
        let id = entry.id.clone();
        let favorite = entry.favorite;
        let kind = match entry.kind {
            HistoryKind::Desk => "翻译",
            HistoryKind::Screenshot => "截图",
        };
        let provider = entry
            .engine
            .model_name
            .as_deref()
            .unwrap_or_else(|| super::engine_label(&entry.engine.provider));
        let preview = |text: &str| {
            text.trim()
                .chars()
                .take(80)
                .collect::<String>()
                .replace(['\r', '\n'], " ")
        };
        let star_id = id.clone();
        let star = Button::new("favorite")
            .small()
            .ghost()
            .disabled(self.busy)
            .icon(IconName::Star)
            .when(favorite, |button| {
                button.bg(accent.opacity(0.12)).text_color(accent)
            })
            .tooltip(if favorite { "取消收藏" } else { "收藏" })
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                let id = star_id.clone();
                this.run(
                    move |store| store.set_favorite(&id, !favorite, now_millis()?),
                    cx,
                );
            }));
        let delete_id = id.clone();
        let delete = Button::new("delete")
            .small()
            .ghost()
            .disabled(self.busy)
            .compact()
            .label("删除")
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                let id = delete_id.clone();
                this.run(move |store| store.delete(&id, now_millis()?), cx);
            }));
        let info = div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_xs()
            .text_color(muted)
            .child(format!("{kind} · {provider}"));
        v_flex()
            .id(SharedString::from(entry.id.clone()))
            .w_full()
            .h(px(104.))
            .px_4()
            .gap_1()
            .justify_center()
            .border_b_1()
            .border_color(cx.theme().border)
            .when(selected, |row| row.bg(accent.opacity(0.10)))
            .when(!selected, |row| row.hover(move |row| row.bg(hover)))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(entry) = this
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.entries.iter().find(|e| e.id == id))
                {
                    this.selected = Some(id.clone());
                    cx.emit(entry.clone());
                    cx.notify();
                }
            }))
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .font(ui::numeric_font(cx))
                    .child(fanyi_platform::local_timestamp(entry.completed_at)),
            )
            .child(
                div()
                    .truncate()
                    .line_height(px(20.))
                    .font_medium()
                    .child(preview(&entry.source_text)),
            )
            .child(
                div()
                    .truncate()
                    .line_height(px(20.))
                    .text_color(cx.theme().secondary_foreground)
                    .child(preview(&entry.translated_text)),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_1()
                    .child(info)
                    .child(star)
                    .child(delete),
            )
    }

    fn footer(&self, snapshot: &HistorySnapshot, cx: &Context<Self>) -> impl IntoElement + use<> {
        let footer = v_flex()
            .gap_2()
            .p_3()
            .border_t_1()
            .border_color(cx.theme().border);
        if self.confirm_clear {
            let cancel = Button::new("cancel-clear")
                .small()
                .label("取消")
                .disabled(self.busy)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm_clear = false;
                    cx.notify();
                }));
            let confirm = Button::new("confirm-clear")
                .small()
                .danger()
                .child(
                    div()
                        .text_color(cx.theme().danger_foreground)
                        .child("确认清空"),
                )
                .disabled(self.busy)
                .on_click(cx.listener(|this, _, _, cx| this.run(HistoryStore::clear, cx)));
            return footer
                .child("清空未收藏的记录？收藏会保留，清空后无法恢复。")
                .child(h_flex().justify_between().child(cancel).child(confirm));
        }
        let toggle = Switch::new("save-history")
            .small()
            .label("自动保存")
            .checked(snapshot.enabled)
            .disabled(self.busy)
            .on_click(cx.listener(|this, &enabled: &bool, _, cx| {
                this.run(move |store| store.set_enabled(enabled), cx);
            }));
        let clear = Button::new("clear-history")
            .small()
            .ghost()
            .label("清空未收藏")
            .disabled(self.busy || !snapshot.entries.iter().any(|entry| !entry.favorite))
            .on_click(cx.listener(|this, _, _, cx| {
                this.confirm_clear = true;
                cx.notify();
            }));
        footer
            .child(h_flex().justify_between().child(toggle).child(clear))
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("保留 30 天，最多 500 条，收藏不清理"),
            )
    }
}

impl Render for Sidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.search.read(cx).value();
        let rows = self
            .snapshot
            .as_ref()
            .map(|s| filtered(&s.entries, &query, self.favorites))
            .unwrap_or_default();
        let body = if rows.is_empty() {
            let empty = if self.snapshot.is_none() {
                if self.busy {
                    "正在加载历史…"
                } else {
                    ""
                }
            } else if !query.trim().is_empty() {
                "没有匹配的翻译记录"
            } else if self.favorites {
                "暂无收藏"
            } else {
                "暂无翻译历史"
            };
            div()
                .pt_8()
                .text_center()
                .text_color(cx.theme().muted_foreground)
                .child(empty)
                .into_any_element()
        } else {
            uniform_list(
                "history-list",
                rows.len(),
                cx.processor(move |this, range: Range<usize>, _, cx| {
                    let entries = &this.snapshot.as_ref().unwrap().entries;
                    range
                        .map(|index| this.row(&entries[rows[index]], cx))
                        .collect()
                }),
            )
            .size_full()
            .into_any_element()
        };
        let filters = [(false, "全部"), (true, "收藏")].map(|(favorites, label)| {
            ui::segment(label, label, self.favorites == favorites, cx)
                .flex_1()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.favorites = favorites;
                    cx.notify();
                }))
        });
        v_flex()
            .w(ui::SIDEBAR_WIDTH)
            .bg(cx.theme().sidebar)
            .when(window.viewport_size().width < ui::TWO_PANES, |panel| {
                panel.w_full()
            })
            .flex_shrink_0()
            .h_full()
            .text_sm()
            .border_r_1()
            .border_color(cx.theme().border)
            .child(
                v_flex()
                    .p_3()
                    .gap_2()
                    .child(
                        Input::new(&self.search)
                            .prefix(
                                Icon::new(IconName::Search)
                                    .size_4()
                                    .text_color(cx.theme().muted_foreground),
                            )
                            .cleanable(true),
                    )
                    .child(ui::segments(cx).children(filters)),
            )
            .when_some(self.error.as_ref(), |panel, error| {
                let retry = Button::new("retry-history")
                    .small()
                    .label("重新加载")
                    .on_click(cx.listener(|this, _, _, cx| this.reload(cx)));
                panel.child(
                    v_flex()
                        .px_2()
                        .text_color(cx.theme().danger)
                        .child(error.clone())
                        .child(retry),
                )
            })
            .child(div().flex_1().min_h_0().overflow_hidden().child(body))
            .when_some(self.snapshot.as_ref(), |panel, snapshot| {
                panel.child(self.footer(snapshot, cx))
            })
    }
}

fn filtered(entries: &[HistoryEntry], query: &str, favorites: bool) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| !favorites || entry.favorite)
        .filter(|(_, entry)| {
            query.is_empty()
                || entry.source_text.to_lowercase().contains(&query)
                || entry.translated_text.to_lowercase().contains(&query)
        })
        .map(|(index, _)| index)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{HistoryEntry, filtered};
    use fanyi_core::{HistoryEngine, HistoryKind, HistoryProvider};

    #[test]
    fn history_search_combines_original_translation_and_favorites_in_order() {
        let entry = |source: &str, translation: &str, favorite| HistoryEntry {
            id: source.into(),
            completed_at: 0,
            kind: HistoryKind::Desk,
            source_text: source.into(),
            translated_text: translation.into(),
            engine: HistoryEngine {
                provider: HistoryProvider::Google,
                model_id: None,
                model_name: None,
            },
            favorite,
        };
        let entries = [
            entry("Hello world", "你好，世界", false),
            entry("Saved screen", "珍藏截图", true),
            entry("世界", "World", true),
        ];
        assert_eq!(filtered(&entries, " WoRLD ", false), [0, 2]);
        assert_eq!(filtered(&entries, "世界", true), [2]);
        assert_eq!(filtered(&entries, "珍藏", true), [1]);
        assert_eq!(filtered(&entries, "   ", true), [1, 2]);
        assert!(filtered(&entries, "hello", true).is_empty());
    }
}
