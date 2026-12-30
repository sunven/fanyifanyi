use fanyi_core::{Config, HistoryKind, HistoryProvider, Model};
use fanyi_platform::ScreenRect;

pub(crate) type Target = (HistoryProvider, Option<Model>);

pub(crate) fn retry_engines(config: &Config) -> impl Iterator<Item = Target> {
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

pub(crate) fn target_label((provider, model): &Target) -> &str {
    model
        .as_ref()
        .map_or_else(|| crate::engine_label(provider), |model| &model.name)
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Attempt {
    id: u64,
    rect: ScreenRect,
    target: Target,
}

impl Attempt {
    pub(super) fn rect(&self) -> ScreenRect {
        self.rect
    }

    pub(super) fn target(&self) -> &Target {
        &self.target
    }
}

struct Active {
    attempt: Attempt,
    recognized: bool,
}

struct Running {
    abort: Option<crate::AbortRequest>,
    _completion: gpui::Task<()>,
}

#[derive(Clone, Copy)]
pub(crate) struct Status<'a> {
    pub(crate) running: bool,
    pub(crate) can_retry: bool,
    pub(crate) text: Option<&'a str>,
}

// C is the owned crop handle: Arc<Capture> in the application and an in-memory
// image in tests. The same transitions and handoff run with either handle.
pub(super) struct Lifecycle<C> {
    capture: C,
    active: Option<Active>,
    running: Option<Running>,
    cached: Option<(ScreenRect, C, String)>,
    retry: Option<Target>,
    status: Option<String>,
    next_id: u64,
    closed: bool,
}

impl<C: Clone> Lifecycle<C> {
    pub(super) fn new(capture: C) -> Self {
        Self {
            capture,
            active: None,
            running: None,
            cached: None,
            retry: None,
            status: None,
            next_id: 0,
            closed: false,
        }
    }

    pub(super) fn capture(&self) -> &C {
        &self.capture
    }

    pub(super) fn status(&self) -> Status<'_> {
        Status {
            running: self.active.is_some(),
            can_retry: !self.closed && self.active.is_none() && self.retry.is_some(),
            text: self.status.as_deref(),
        }
    }

    pub(super) fn selection_changed(&mut self) -> bool {
        if self.closed || self.active.is_some() {
            return false;
        }
        self.status = None;
        self.retry = None;
        true
    }

    pub(super) fn submit(
        &mut self,
        rect: ScreenRect,
        config: &Config,
        launch: impl FnOnce(Attempt, Option<(C, String)>) -> gpui::Task<()>,
    ) -> bool {
        self.start(rect, config, None, launch)
    }

    pub(super) fn retry(
        &mut self,
        rect: ScreenRect,
        target: Target,
        config: &Config,
        launch: impl FnOnce(Attempt, Option<(C, String)>) -> gpui::Task<()>,
    ) -> bool {
        if !self.status().can_retry || self.cached.as_ref().map(|(r, _, _)| *r) != Some(rect) {
            return false;
        }
        self.start(rect, config, Some(target), launch)
    }

    fn start(
        &mut self,
        rect: ScreenRect,
        config: &Config,
        selected: Option<Target>,
        launch: impl FnOnce(Attempt, Option<(C, String)>) -> gpui::Task<()>,
    ) -> bool {
        if self.closed || self.active.is_some() {
            return false;
        }
        let cached = self
            .cached
            .take()
            .filter(|(r, _, _)| *r == rect)
            .map(|(_, crop, text)| (crop, text));
        let target = selected
            .or_else(|| self.retry.take())
            .filter(|_| cached.is_some())
            .unwrap_or_else(|| {
                let provider = config.translation_provider.clone();
                let model = (provider == HistoryProvider::Ai)
                    .then(|| config.active_model().cloned())
                    .flatten();
                (provider, model)
            });
        self.retry = None;
        self.next_id += 1;
        let attempt = Attempt {
            id: self.next_id,
            rect,
            target,
        };
        self.status = Some(
            if cached.is_some() {
                "正在翻译…"
            } else {
                "正在本机识别英文…"
            }
            .into(),
        );
        self.active = Some(Active {
            attempt: attempt.clone(),
            recognized: false,
        });
        self.running = Some(Running {
            abort: None,
            _completion: launch(attempt, cached),
        });
        true
    }

    pub(super) fn recognized(
        &mut self,
        attempt: &Attempt,
        result: Result<(C, String), String>,
    ) -> bool {
        let Some(active) = self.active.as_mut().filter(|a| a.attempt == *attempt) else {
            return false;
        };
        if active.recognized {
            return false;
        }
        match result {
            Ok((crop, text)) => {
                active.recognized = true;
                self.cached = Some((attempt.rect, crop, text));
                self.status = Some("正在翻译…".into());
                true
            }
            Err(error) => {
                self.failed(error, None);
                false
            }
        }
    }

    pub(super) fn attach_translation(
        &mut self,
        attempt: &Attempt,
        abort: crate::AbortRequest,
    ) -> bool {
        if !self
            .active
            .as_ref()
            .is_some_and(|a| a.attempt == *attempt && a.recognized)
        {
            return false;
        }
        let Some(running) = self.running.as_mut().filter(|r| r.abort.is_none()) else {
            return false;
        };
        running.abort = Some(abort);
        true
    }

    // These local callbacks replace the actual handoff joins in tests. They do
    // not form an independently exposed window interface. Production passes its
    // Window/Context once and calls GPUI directly inside the screenshot module.
    pub(super) fn finish<X>(
        &mut self,
        attempt: &Attempt,
        result: Result<String, String>,
        cx: &mut X,
        open: impl FnOnce(C, String, &mut X) -> Result<(), String>,
        record: impl FnOnce(crate::request::HistoryWrite, &mut X),
        close: impl FnOnce(&mut X),
    ) -> bool {
        if !self
            .active
            .as_ref()
            .is_some_and(|a| a.attempt == *attempt && a.recognized)
        {
            return false;
        }
        self.active = None;
        // This may release the task currently executing finish. All handoff
        // work below must complete in this synchronous update, before any await.
        self.running.take();
        let translation = match result {
            Ok(text) => text,
            Err(error) => {
                self.failed(
                    format!("{}：{error}", target_label(&attempt.target)),
                    Some(attempt.target.clone()),
                );
                return true;
            }
        };
        let (_, crop, source_text) = self.cached.as_ref().expect("accepted OCR is cached");
        if let Err(error) = open(crop.clone(), translation.clone(), cx) {
            self.failed(error, Some(attempt.target.clone()));
            return true;
        }
        let history = crate::request::HistoryWrite {
            kind: HistoryKind::Screenshot,
            source_text: source_text.clone(),
            translated_text: translation,
            engine: crate::history_engine(attempt.target.0.clone(), attempt.target.1.as_ref()),
        };
        self.closed = true;
        self.cached = None;
        self.retry = None;
        self.status = None;
        record(history, cx);
        close(cx);
        true
    }

    fn failed(&mut self, error: String, retry: Option<Target>) {
        self.active = None;
        self.running.take();
        self.retry = retry;
        self.status = Some(format!("{error} · 重新框选或按回车重试"));
    }

    pub(super) fn cancel<X>(&mut self, cx: &mut X, close: impl FnOnce(&mut X)) -> bool {
        if self.closed {
            return false;
        }
        self.closed = true;
        self.active = None;
        self.running.take();
        self.cached = None;
        self.retry = None;
        self.status = None;
        close(cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    const RECT: ScreenRect = ScreenRect {
        x: 10.,
        y: 10.,
        width: 40.,
        height: 30.,
    };

    #[derive(Default)]
    struct Reading {
        events: Vec<&'static str>,
        fail_open: bool,
        image: Option<Arc<str>>,
        history: Vec<crate::request::HistoryWrite>,
    }

    impl Reading {
        fn open(&mut self, image: Arc<str>, _: String) -> Result<(), String> {
            self.events.push("open");
            if self.fail_open {
                return Err("cannot open reader".into());
            }
            self.image = Some(image);
            Ok(())
        }
    }

    fn submit(
        state: &mut Lifecycle<Arc<str>>,
        config: &Config,
        rect: ScreenRect,
    ) -> (Attempt, Option<(Arc<str>, String)>) {
        let mut dispatched = None;
        assert!(state.submit(rect, config, |attempt, cached| {
            dispatched = Some((attempt, cached));
            gpui::Task::ready(())
        }));
        dispatched.unwrap()
    }

    fn recognized(state: &mut Lifecycle<Arc<str>>, attempt: &Attempt) {
        assert!(state.recognized(attempt, Ok((Arc::from("crop"), "recognized".into()))));
    }

    fn finish(
        state: &mut Lifecycle<Arc<str>>,
        attempt: &Attempt,
        result: Result<String, String>,
        reading: &mut Reading,
    ) -> bool {
        state.finish(
            attempt,
            result,
            reading,
            |crop, text, reading| reading.open(crop, text),
            |entry, reading| {
                reading.events.push("history");
                reading.history.push(entry);
            },
            |reading| reading.events.push("close"),
        )
    }

    #[test]
    fn duplicate_submit_and_drag_cannot_change_running_recognition() {
        let mut state = Lifecycle::new(Arc::<str>::from("full"));
        let (attempt, cached) = submit(&mut state, &Config::default(), RECT);
        assert!(cached.is_none());
        assert_eq!(state.status().text, Some("正在本机识别英文…"));
        assert!(state.status().running);
        assert!(!state.selection_changed());
        assert!(!state.submit(RECT, &Config::default(), |_, _| panic!("duplicate")));
        let mut reading = Reading::default();
        assert!(!finish(
            &mut state,
            &attempt,
            Ok("too early".into()),
            &mut reading
        ));
        assert!(reading.events.is_empty());
        recognized(&mut state, &attempt);
        assert!(!state.recognized(&attempt, Ok((Arc::from("duplicate"), "late".into()))));
        assert_eq!(state.status().text, Some("正在翻译…"));
    }

    #[test]
    fn recognition_failure_keeps_selection_and_retries_the_current_default() {
        let mut state = Lifecycle::new(Arc::<str>::from("full"));
        let (attempt, _) = submit(&mut state, &Config::default(), RECT);
        assert!(!state.recognized(&attempt, Err("no English".into())));
        assert!(!state.status().running);
        assert!(!state.status().can_retry);
        assert_eq!(
            state.status().text,
            Some("no English · 重新框选或按回车重试")
        );
        let config = Config {
            translation_provider: HistoryProvider::Microsoft,
            ..Config::default()
        };
        let (retry, cached) = submit(&mut state, &config, RECT);
        assert!(cached.is_none());
        assert_eq!(retry.target(), &(HistoryProvider::Microsoft, None));
        assert!(!state.recognized(&attempt, Ok((Arc::from("old crop"), "late".into()))));
        assert!(state.status().running);
    }

    #[test]
    fn same_selection_retry_preserves_the_full_model_snapshot_after_config_changes() {
        let mut state = Lifecycle::new(Arc::<str>::from("full"));
        let mut config = Config {
            translation_provider: HistoryProvider::Ai,
            ..Config::default()
        };
        let original = config.active_model().unwrap().clone();
        let (first, _) = submit(&mut state, &config, RECT);
        recognized(&mut state, &first);
        let mut reading = Reading::default();
        assert!(finish(
            &mut state,
            &first,
            Err("offline".into()),
            &mut reading
        ));
        assert!(reading.events.is_empty());
        config.models[0].name = "edited after failure".into();
        config.models[0].base_url = "http://example.invalid/edited".into();
        config.translation_provider = HistoryProvider::Microsoft;
        let (retry, cached) = submit(&mut state, &config, RECT);
        assert_eq!(
            cached.as_ref().map(|(_, text)| text.as_str()),
            Some("recognized")
        );
        assert_eq!(
            retry.target(),
            &(HistoryProvider::Ai, Some(original.clone()))
        );
        assert!(state.recognized(&retry, Ok(cached.unwrap())));
        assert!(finish(
            &mut state,
            &retry,
            Err("offline again".into()),
            &mut reading
        ));
        config.models.clear();
        let (retry, cached) = submit(&mut state, &config, RECT);
        assert_eq!(retry.target(), &(HistoryProvider::Ai, Some(original)));
        assert!(cached.is_some());
    }

    #[test]
    fn resetting_retry_reuses_unchanged_ocr_but_reads_the_current_default() {
        let mut state = Lifecycle::new(Arc::<str>::from("full"));
        let (first, _) = submit(&mut state, &Config::default(), RECT);
        recognized(&mut state, &first);
        let mut reading = Reading::default();
        finish(&mut state, &first, Err("offline".into()), &mut reading);
        assert!(state.selection_changed());
        assert_eq!(state.status().text, None);
        assert!(!state.status().can_retry);
        let config = Config {
            translation_provider: HistoryProvider::Microsoft,
            ..Config::default()
        };
        let (retry, cached) = submit(&mut state, &config, RECT);
        assert_eq!(cached, Some((Arc::from("crop"), "recognized".into())));
        assert_eq!(retry.target(), &(HistoryProvider::Microsoft, None));
    }

    #[test]
    fn changed_rectangle_discards_ocr_and_retry_target() {
        let mut state = Lifecycle::new(Arc::<str>::from("full"));
        let (first, _) = submit(&mut state, &Config::default(), RECT);
        recognized(&mut state, &first);
        finish(
            &mut state,
            &first,
            Err("offline".into()),
            &mut Reading::default(),
        );
        let config = Config {
            translation_provider: HistoryProvider::Microsoft,
            ..Config::default()
        };
        let changed = ScreenRect { x: 20., ..RECT };
        assert!(!state.retry(
            changed,
            (HistoryProvider::Google, None),
            &config,
            |_, _| panic!("stale menu")
        ));
        let (next, cached) = submit(&mut state, &config, changed);
        assert!(cached.is_none());
        assert_eq!(next.target(), &(HistoryProvider::Microsoft, None));
    }

    #[test]
    fn chosen_retry_records_the_selected_model_without_changing_defaults() {
        let mut state = Lifecycle::new(Arc::<str>::from("full"));
        let mut config = Config::default();
        let mut model = config.models[0].clone();
        model.id = "alternate".into();
        model.name = "备用模型".into();
        config.models.push(model.clone());
        let choices: Vec<_> = retry_engines(&config).collect();
        assert_eq!(choices.len(), 4);
        assert_eq!(choices[0], (HistoryProvider::Google, None));
        assert_eq!(choices[1], (HistoryProvider::Microsoft, None));
        let (first, _) = submit(&mut state, &config, RECT);
        recognized(&mut state, &first);
        let mut reading = Reading::default();
        finish(&mut state, &first, Err("offline".into()), &mut reading);
        let mut dispatched = None;
        assert!(
            state.retry(RECT, choices[3].clone(), &config, |attempt, cached| {
                dispatched = Some((attempt, cached));
                gpui::Task::ready(())
            })
        );
        let (retry, cached) = dispatched.unwrap();
        assert!(state.recognized(&retry, Ok(cached.unwrap())));
        assert!(finish(&mut state, &retry, Ok("译文".into()), &mut reading));
        assert_eq!(reading.events, ["open", "history", "close"]);
        let history = &reading.history[0];
        assert_eq!(history.kind, HistoryKind::Screenshot);
        assert_eq!(history.source_text, "recognized");
        assert_eq!(history.translated_text, "译文");
        assert_eq!(history.engine.model_id, Some(model.id));
        assert_eq!(history.engine.model_name, Some(model.name));
        assert_eq!(config.active_model_id, "default-1");
        assert_eq!(config.translation_provider, HistoryProvider::Google);
        assert!(!finish(
            &mut state,
            &retry,
            Ok("duplicate".into()),
            &mut reading
        ));
        assert!(!state.cancel(&mut reading, |r| r.events.push("cancel")));
        assert_eq!(reading.events, ["open", "history", "close"]);
    }

    #[test]
    fn web_retry_never_uses_the_default_ai_model() {
        let mut state = Lifecycle::new(Arc::<str>::from("full"));
        let config = Config {
            translation_provider: HistoryProvider::Ai,
            ..Config::default()
        };
        let (first, _) = submit(&mut state, &config, RECT);
        recognized(&mut state, &first);
        let mut reading = Reading::default();
        finish(&mut state, &first, Err("offline".into()), &mut reading);
        let mut dispatched = None;
        assert!(state.retry(
            RECT,
            (HistoryProvider::Microsoft, None),
            &config,
            |attempt, cached| {
                dispatched = Some((attempt, cached));
                gpui::Task::ready(())
            }
        ));
        let (retry, cached) = dispatched.unwrap();
        assert_eq!(retry.target(), &(HistoryProvider::Microsoft, None));
        assert!(state.recognized(&retry, Ok(cached.unwrap())));
        finish(&mut state, &retry, Ok("译文".into()), &mut reading);
        assert_eq!(reading.history[0].engine.model_id, None);
    }

    #[test]
    fn failed_reader_open_keeps_ocr_and_retranslates_before_retrying_handoff() {
        let mut state = Lifecycle::new(Arc::<str>::from("full"));
        let config = Config::default();
        let (first, _) = submit(&mut state, &config, RECT);
        recognized(&mut state, &first);
        let mut reading = Reading {
            fail_open: true,
            ..Reading::default()
        };
        assert!(finish(
            &mut state,
            &first,
            Ok("first translation".into()),
            &mut reading
        ));
        assert_eq!(reading.events, ["open"]);
        assert!(reading.history.is_empty());
        assert!(state.status().can_retry);
        assert!(!state.status().running);
        let (retry, cached) = submit(&mut state, &config, RECT);
        assert!(state.recognized(&retry, Ok(cached.unwrap())));
        assert!(!finish(
            &mut state,
            &first,
            Ok("late first".into()),
            &mut reading
        ));
        assert!(state.status().running);
        reading.fail_open = false;
        assert!(finish(
            &mut state,
            &retry,
            Ok("second translation".into()),
            &mut reading
        ));
        assert_eq!(reading.events, ["open", "open", "history", "close"]);
        assert_eq!(reading.history[0].translated_text, "second translation");
    }

    #[test]
    fn cancelling_recognition_voids_late_results_and_closes_once() {
        let mut state = Lifecycle::new(Arc::<str>::from("full"));
        let (attempt, _) = submit(&mut state, &Config::default(), RECT);
        let mut reading = Reading::default();
        assert!(state.cancel(&mut reading, |r| r.events.push("cancel")));
        assert!(!state.recognized(&attempt, Ok((Arc::from("late"), "text".into()))));
        assert!(!finish(
            &mut state,
            &attempt,
            Ok("late".into()),
            &mut reading
        ));
        assert!(!state.cancel(&mut reading, |r| r.events.push("duplicate")));
        assert!(!state.submit(RECT, &Config::default(), |_, _| panic!("closed")));
        assert_eq!(reading.events, ["cancel"]);
        assert!(!state.status().running);
    }

    #[test]
    fn reader_retains_the_crop_after_selector_state_is_released() {
        let full: Arc<str> = Arc::from("full");
        let full_weak = Arc::downgrade(&full);
        let crop: Arc<str> = Arc::from("crop");
        let crop_weak = Arc::downgrade(&crop);
        let mut state = Lifecycle::new(full);
        let (attempt, _) = submit(&mut state, &Config::default(), RECT);
        assert!(state.recognized(&attempt, Ok((crop, "text".into()))));
        let mut reading = Reading::default();
        finish(&mut state, &attempt, Ok("译文".into()), &mut reading);
        drop(state);
        assert!(full_weak.upgrade().is_none());
        assert!(crop_weak.upgrade().is_some());
        drop(reading);
        assert!(crop_weak.upgrade().is_none());
    }

    #[test]
    fn cancellation_and_drop_abort_owned_translation_tasks() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        for cancel in [true, false] {
            let mut state = Lifecycle::new(Arc::<str>::from("full"));
            let (attempt, _) = submit(&mut state, &Config::default(), RECT);
            recognized(&mut state, &attempt);
            let (started, ready) = tokio::sync::oneshot::channel();
            let task = runtime.spawn(async move {
                started.send(()).unwrap();
                std::future::pending::<()>().await;
            });
            runtime.block_on(ready).unwrap();
            assert!(state.attach_translation(&attempt, crate::AbortRequest(task.abort_handle())));
            let mut reading = Reading::default();
            if cancel {
                state.cancel(&mut reading, |r| r.events.push("cancel"));
                assert!(!finish(
                    &mut state,
                    &attempt,
                    Err("late error".into()),
                    &mut reading
                ));
                assert!(!finish(
                    &mut state,
                    &attempt,
                    Ok("late success".into()),
                    &mut reading
                ));
                assert_eq!(reading.events, ["cancel"]);
            }
            drop(state);
            let result = runtime.block_on(async {
                tokio::time::timeout(std::time::Duration::from_secs(1), task).await
            });
            assert!(result.unwrap().unwrap_err().is_cancelled());
        }
    }
}
