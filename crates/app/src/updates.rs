use super::updater::{self, Update};
use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    h_flex,
    progress::Progress,
    v_flex,
};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::runtime::Runtime;

pub(super) struct Updates {
    runtime: Arc<Runtime>,
    ignored: PathBuf,
    status: Status,
}

enum Status {
    Idle,
    Checking,
    Current,
    Available(Update),
    Downloading(Option<u8>),
    Failed(String, Option<Update>),
}

fn save_ignored(path: &std::path::Path, version: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, version)
}

impl Updates {
    pub(super) fn new(
        dir: &std::path::Path,
        runtime: Arc<Runtime>,
        cx: &mut Context<Self>,
    ) -> Self {
        if updater::enabled() {
            cx.spawn(async move |view, cx| {
                loop {
                    if view.update(cx, |this, cx| this.check(false, cx)).is_err() {
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_secs(24 * 60 * 60))
                        .await;
                }
            })
            .detach();
        }
        Self {
            runtime,
            ignored: dir.join("ignored-update-v1.txt"),
            status: Status::Idle,
        }
    }

    pub(super) fn available(&self) -> Option<&str> {
        match &self.status {
            Status::Available(update) => Some(&update.version),
            _ => None,
        }
    }

    fn check(&mut self, manual: bool, cx: &mut Context<Self>) {
        if matches!(self.status, Status::Checking | Status::Downloading(_)) {
            return;
        }
        self.status = Status::Checking;
        cx.notify();
        let task = self.runtime.spawn(updater::check());
        cx.spawn(async move |view, cx| {
            let result = task.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = view.update(cx, |this, cx| {
                this.status = match result {
                    Ok(Some(update)) => {
                        let ignored = std::fs::read_to_string(&this.ignored).ok();
                        if updater::offer(&update.version, ignored.as_deref(), manual) {
                            Status::Available(update)
                        } else {
                            Status::Idle
                        }
                    }
                    Ok(None) => Status::Current,
                    Err(error) => Status::Failed(error, None),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn install(&mut self, cx: &mut Context<Self>) {
        let update = match &self.status {
            Status::Available(update) | Status::Failed(_, Some(update)) => update.clone(),
            _ => return,
        };
        self.status = Status::Downloading(None);
        cx.notify();
        let (sender, mut progress) = tokio::sync::mpsc::unbounded_channel();
        let task = self.runtime.spawn(async move {
            let result = update
                .install(|p| {
                    let _ = sender.send(p);
                })
                .await;
            (update, result)
        });
        cx.spawn(async move |view, cx| {
            while let Some(p) = progress.recv().await {
                let _ = view.update(cx, |this, cx| {
                    this.status = Status::Downloading(p);
                    cx.notify();
                });
            }
            let result = task.await;
            let _ = view.update(cx, |this, cx| {
                this.status = match result {
                    Ok((_, Ok(()))) => return cx.restart(),
                    Ok((update, Err(e))) => Status::Failed(e, Some(update)),
                    Err(e) => Status::Failed(e.to_string(), None),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn ignore(&mut self, cx: &mut Context<Self>) {
        let Some(version) = self.available() else {
            return;
        };
        self.status = match save_ignored(&self.ignored, version) {
            Ok(()) => Status::Idle,
            Err(e) => Status::Failed(format!("无法保存忽略的版本：{e}"), None),
        };
        cx.notify();
    }
}

impl Render for Updates {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = match &self.status {
            Status::Idle => None,
            Status::Checking => Some("正在检查更新…".into()),
            Status::Current => Some("已是最新版本".into()),
            Status::Available(update) => Some(format!("发现新版本 {}", update.version)),
            Status::Downloading(Some(100)) => Some("正在验证并安装更新…".into()),
            Status::Downloading(Some(percent)) => Some(format!("正在下载 {percent}%")),
            Status::Downloading(None) => Some("正在下载更新…".into()),
            Status::Failed(e, _) => Some(e.clone()),
        };
        let notes = match &self.status {
            Status::Available(update) | Status::Failed(_, Some(update)) => update.notes.clone(),
            _ => None,
        };
        let busy = matches!(self.status, Status::Checking | Status::Downloading(_));
        let retry = matches!(self.status, Status::Failed(_, Some(_)));
        let progress = match self.status {
            Status::Downloading(progress) => progress,
            _ => None,
        };
        v_flex()
            .gap_2()
            .mt_2()
            .pt_4()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .gap_2()
                    .min_h(px(28.))
                    .child(div().text_base().font_medium().child("软件更新"))
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(concat!("当前版本 ", env!("CARGO_PKG_VERSION"))),
                    )
                    .when(self.available().is_some(), |bar| {
                        bar.child(
                            Button::new("ignore")
                                .small()
                                .h_7()
                                .compact()
                                .ghost()
                                .label("忽略此版本")
                                .on_click(cx.listener(|this, _, _, cx| this.ignore(cx))),
                        )
                    })
                    .when(self.available().is_some() || retry, |bar| {
                        bar.child(
                            crate::ui::primary(
                                "install",
                                if retry {
                                    "重试安装并重启"
                                } else {
                                    "安装并重启"
                                },
                                cx,
                            )
                            .small()
                            .h_7()
                            .on_click(cx.listener(|this, _, _, cx| this.install(cx))),
                        )
                    })
                    .when(!busy && self.available().is_none(), |bar| {
                        bar.child(
                            Button::new("check")
                                .small()
                                .h_7()
                                .label("检查更新")
                                .on_click(cx.listener(|this, _, _, cx| this.check(true, cx))),
                        )
                    }),
            )
            .when_some(notes, |body, notes| {
                body.child(div().text_sm().line_height(px(20.)).child(notes))
            })
            .when_some(progress, |body, percent| {
                body.child(
                    Progress::new()
                        .value(f32::from(percent))
                        .h_1()
                        .bg(cx.theme().primary),
                )
            })
            .when_some(status, |body, status| {
                body.child(
                    div()
                        .text_sm()
                        .text_color(if matches!(self.status, Status::Failed(..)) {
                            cx.theme().danger
                        } else {
                            cx.theme().muted_foreground
                        })
                        .child(status),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn can_ignore_before_any_settings_have_been_saved() {
        let dir = std::env::temp_dir().join(format!(
            "fanyi-ignore-{}-{}",
            std::process::id(),
            fanyi_core::now_millis().unwrap()
        ));
        let path = dir.join("ignored-update-v1.txt");
        super::save_ignored(&path, "1.2.3").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "1.2.3");
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
