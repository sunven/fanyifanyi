use std::time::Duration;

use fanyi_core::{
    Config, DictionaryResult, HistoryEngine, HistoryEntry, HistoryKind, HistoryProvider, Model,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Translation,
    Dictionary,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    id: u64,
    mode: Mode,
    source: String,
    provider: Option<HistoryProvider>,
    model: Option<Model>,
}

impl Request {
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn provider(&self) -> Option<&HistoryProvider> {
        self.provider.as_ref()
    }

    pub fn model(&self) -> Option<&Model> {
        self.model.as_ref()
    }
}

#[derive(Clone, Debug)]
pub enum Completion {
    Translation(String),
    Dictionary(DictionaryResult),
}

#[derive(Debug)]
pub struct HistoryWrite {
    pub kind: HistoryKind,
    pub source_text: String,
    pub translated_text: String,
    pub engine: HistoryEngine,
}

#[derive(Debug)]
pub enum Finish {
    Ignored,
    Accepted { history: Option<HistoryWrite> },
}

#[derive(Clone, Copy, Debug)]
pub struct Status<'a> {
    pub composing: bool,
    pub active: Option<u64>,
    pub stopped: bool,
    pub error: Option<&'a str>,
}

#[derive(Default)]
pub struct Requests {
    mode: Mode,
    source: String,
    provider: Option<HistoryProvider>,
    model_id: Option<String>,
    active: Option<Request>,
    translation: Option<String>,
    dictionary: Option<DictionaryResult>,
    next_id: u64,
    debounce: Option<gpui::Task<()>>,
    running: Option<(crate::AbortRequest, gpui::Task<()>)>,
    composing: bool,
    stopped: bool,
    error: Option<String>,
}

impl Requests {
    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn provider(&self, config: &Config) -> HistoryProvider {
        self.provider
            .clone()
            .unwrap_or_else(|| config.translation_provider.clone())
    }

    pub fn model_id(&self) -> Option<&str> {
        self.model_id.as_deref()
    }

    pub fn status(&self) -> Status<'_> {
        Status {
            composing: self.composing,
            active: self.active.as_ref().map(Request::id),
            stopped: self.stopped,
            error: self.error.as_deref(),
        }
    }

    pub fn dictionary(&self) -> Option<&DictionaryResult> {
        self.dictionary.as_ref()
    }

    pub fn result(&self) -> Option<&str> {
        match self.mode {
            Mode::Translation => self.translation.as_deref(),
            Mode::Dictionary => self.dictionary.as_ref().map(DictionaryResult::plain_text),
        }
    }

    pub fn can_start(&self) -> bool {
        !self.composing
            && self.active.is_none()
            && self.result().is_none()
            && !self.source.trim().is_empty()
    }

    fn set_source(&mut self, source: String) -> bool {
        if self.source == source {
            return false;
        }
        *self = Self {
            source,
            mode: self.mode,
            next_id: self.next_id,
            ..Self::default()
        };
        true
    }

    /// `schedule` creates a cancel-on-drop task; its callback runs after this update.
    pub fn input(
        &mut self,
        committed_change: Option<String>,
        composing: bool,
        schedule: impl FnOnce(Duration) -> gpui::Task<()>,
    ) -> bool {
        let was_composing = self.composing;
        if composing {
            if was_composing {
                return false;
            }
            self.composing = true;
            self.cancel();
            return true;
        }
        let changed = committed_change.is_some_and(|source| self.set_source(source));
        if !changed && !was_composing {
            return false;
        }
        self.composing = false;
        self.cancel();
        self.stopped = false;
        self.error = None;
        if self.can_start() {
            self.debounce = Some(schedule(Duration::from_millis(500)));
        }
        true
    }

    /// `launch` creates the request and completion tasks without reentering this state.
    pub fn start(
        &mut self,
        config: &Config,
        launch: impl FnOnce(Request) -> (crate::AbortRequest, gpui::Task<()>),
    ) -> bool {
        self.debounce.take();
        if !self.can_start() {
            return false;
        }
        let provider = (self.mode == Mode::Translation).then(|| {
            self.provider
                .get_or_insert_with(|| config.translation_provider.clone())
                .clone()
        });
        // Pin the ID across retries, but resolve fresh metadata for each dispatch.
        let model = if provider == Some(HistoryProvider::Ai) {
            let id = self
                .model_id
                .get_or_insert_with(|| config.active_model_id.clone());
            config.models.iter().find(|model| model.id == *id).cloned()
        } else {
            None
        };
        self.next_id += 1;
        let request = Request {
            id: self.next_id,
            mode: self.mode,
            source: self.source.clone(),
            provider,
            model,
        };
        self.stopped = false;
        self.error = None;
        self.active = Some(request.clone());
        self.running = Some(launch(request));
        true
    }

    pub fn switch_mode(
        &mut self,
        mode: Mode,
        config: &Config,
        launch: impl FnOnce(Request) -> (crate::AbortRequest, gpui::Task<()>),
    ) -> bool {
        if self.mode == mode {
            return false;
        }
        self.cancel();
        self.mode = mode;
        self.stopped = false;
        self.error = None;
        self.start(config, launch);
        true
    }

    pub fn switch_provider(
        &mut self,
        provider: HistoryProvider,
        model_id: Option<String>,
        config: &Config,
        launch: impl FnOnce(Request) -> (crate::AbortRequest, gpui::Task<()>),
    ) -> bool {
        if self.provider(config) == provider && self.model_id == model_id {
            return false;
        }
        self.cancel();
        self.provider = Some(provider);
        self.model_id = model_id;
        self.translation = None;
        self.stopped = false;
        self.error = None;
        self.start(config, launch);
        true
    }

    pub fn show_source(
        &mut self,
        source: String,
        config: &Config,
        launch: impl FnOnce(Request) -> (crate::AbortRequest, gpui::Task<()>),
    ) -> bool {
        let was_composing = self.composing;
        let changed = self.set_source(source);
        if was_composing {
            self.composing = false;
            self.cancel();
            self.stopped = false;
            self.error = None;
        }
        let started = self.start(config, launch);
        changed || was_composing || started
    }

    pub fn restore(&mut self, entry: &HistoryEntry) {
        *self = Self {
            source: entry.source_text.clone(),
            translation: Some(entry.translated_text.clone()),
            provider: Some(entry.engine.provider.clone()),
            model_id: entry.engine.model_id.clone(),
            next_id: self.next_id,
            ..Self::default()
        };
    }

    pub fn stop(&mut self, id: u64) -> bool {
        if self.active.as_ref().map(Request::id) != Some(id) {
            return false;
        }
        self.cancel();
        self.stopped = true;
        true
    }

    pub fn cancel(&mut self) {
        self.debounce.take();
        self.running.take();
        self.active = None;
    }

    pub fn finish(&mut self, request: &Request, result: Result<Completion, String>) -> Finish {
        if self.active.as_ref() != Some(request) || self.mode != request.mode {
            return Finish::Ignored;
        }
        if matches!(
            (&result, request.mode),
            (Ok(Completion::Dictionary(_)), Mode::Translation)
                | (Ok(Completion::Translation(_)), Mode::Dictionary)
        ) {
            return Finish::Ignored;
        }
        self.active = None;
        // This can drop the task calling finish. Consume history in this same
        // synchronous update, before awaiting anything else.
        self.running.take();
        let history = match result {
            Ok(Completion::Translation(text)) => {
                self.error = None;
                self.translation = Some(text.clone());
                Some(HistoryWrite {
                    kind: HistoryKind::Desk,
                    source_text: request.source.clone(),
                    translated_text: text,
                    engine: crate::history_engine(
                        request
                            .provider
                            .clone()
                            .expect("translation has a provider"),
                        request.model(),
                    ),
                })
            }
            Ok(Completion::Dictionary(entry)) => {
                self.error = None;
                self.dictionary = Some(entry);
                None
            }
            Err(error) => {
                self.error = Some(error);
                None
            }
        };
        Finish::Accepted { history }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fanyi_core::{DictionaryEntry, DictionarySense};

    struct Harness {
        runtime: tokio::runtime::Runtime,
        scheduled: Vec<Duration>,
        dispatched: Vec<Request>,
        tasks: Vec<Option<tokio::task::JoinHandle<()>>>,
    }

    impl Harness {
        fn new() -> Self {
            Self {
                runtime: tokio::runtime::Builder::new_current_thread()
                    .enable_time()
                    .build()
                    .unwrap(),
                scheduled: Vec::new(),
                dispatched: Vec::new(),
                tasks: Vec::new(),
            }
        }

        fn schedule(&mut self, delay: Duration) -> gpui::Task<()> {
            self.scheduled.push(delay);
            gpui::Task::ready(())
        }

        fn launch(&mut self, request: Request) -> (crate::AbortRequest, gpui::Task<()>) {
            self.dispatched.push(request);
            let (started, ready) = tokio::sync::oneshot::channel();
            let task = self.runtime.spawn(async move {
                started.send(()).unwrap();
                std::future::pending::<()>().await;
            });
            self.runtime.block_on(ready).unwrap();
            let abort = crate::AbortRequest(task.abort_handle());
            self.tasks.push(Some(task));
            (abort, gpui::Task::ready(()))
        }

        fn latest(&self) -> Request {
            self.dispatched.last().unwrap().clone()
        }

        fn assert_aborted(&mut self, index: usize) {
            let task = self.tasks[index].take().unwrap();
            let result = self
                .runtime
                .block_on(async { tokio::time::timeout(Duration::from_secs(1), task).await });
            assert!(result.unwrap().unwrap_err().is_cancelled());
        }

        fn assert_running(&self, index: usize) {
            self.runtime.block_on(tokio::task::yield_now());
            assert!(!self.tasks[index].as_ref().unwrap().is_finished());
        }
    }

    fn dictionary(word: &str, meaning: &str) -> DictionaryResult {
        DictionaryResult::from_entry(DictionaryEntry {
            word: word.into(),
            senses: vec![DictionarySense {
                part_of_speech: Some("n.".into()),
                meaning: meaning.into(),
            }],
            ..Default::default()
        })
    }

    fn saved() -> HistoryEntry {
        HistoryEntry {
            id: "saved".into(),
            completed_at: 1,
            kind: HistoryKind::Desk,
            source_text: "  saved source\n".into(),
            translated_text: "已保存".into(),
            engine: HistoryEngine {
                provider: HistoryProvider::Ai,
                model_id: Some("saved-model".into()),
                model_name: Some("Saved Model".into()),
            },
            favorite: false,
        }
    }

    fn accepted_without_history(finish: Finish) {
        assert!(matches!(finish, Finish::Accepted { history: None }));
    }

    #[test]
    fn committed_input_schedules_once_and_immediate_submit_launches_once() {
        let config = Config::default();
        let mut harness = Harness::new();
        let mut state = Requests::default();
        assert!(!state.input(None, false, |d| harness.schedule(d)));
        assert!(state.input(Some("  \n".into()), false, |d| harness.schedule(d)));
        assert!(!state.can_start());
        assert!(!state.start(&config, |r| harness.launch(r)));
        assert!(harness.scheduled.is_empty());
        assert!(state.input(Some("  hello\n".into()), false, |d| harness.schedule(d)));
        assert_eq!(state.source(), "  hello\n");
        assert_eq!(harness.scheduled, [Duration::from_millis(500)]);
        assert!(!state.input(None, false, |d| harness.schedule(d)));
        assert!(!state.input(Some("  hello\n".into()), false, |d| harness.schedule(d)));
        assert_eq!(harness.scheduled.len(), 1);
        assert!(state.start(&config, |r| harness.launch(r)));
        let request = harness.latest();
        assert_eq!(request.source(), "  hello\n");
        assert!(!state.start(&config, |r| harness.launch(r)));
        assert_eq!(harness.dispatched.len(), 1);
        assert!(!state.can_start());
        assert!(!state.input(None, false, |d| harness.schedule(d)));
        assert!(matches!(
            state.finish(&request, Ok(Completion::Translation("你好".into()))),
            Finish::Accepted { history: Some(_) }
        ));
        harness.assert_aborted(0);
        assert!(!state.can_start());
        assert!(!state.start(&config, |r| harness.launch(r)));
        assert_eq!(state.result(), Some("你好"));
    }

    #[test]
    fn composition_with_the_same_committed_text_preserves_cache_and_selection() {
        let config = Config {
            translation_provider: HistoryProvider::Microsoft,
            ..Default::default()
        };
        let mut harness = Harness::new();
        let mut state = Requests::default();
        assert!(state.show_source("中文".into(), &config, |r| harness.launch(r)));
        let request = harness.latest();
        state.finish(&request, Ok(Completion::Translation("Chinese".into())));
        assert!(state.input(Some("未提交".into()), true, |d| harness.schedule(d)));
        assert!(state.status().composing);
        assert_eq!(state.source(), "中文");
        assert_eq!(state.result(), Some("Chinese"));
        assert_eq!(
            state.provider(&Config::default()),
            HistoryProvider::Microsoft
        );
        assert!(!state.start(&config, |r| harness.launch(r)));
        assert!(!state.input(None, true, |d| harness.schedule(d)));
        assert!(state.input(None, false, |d| harness.schedule(d)));
        assert!(!state.status().composing);
        assert!(harness.scheduled.is_empty());
        assert_eq!(harness.dispatched.len(), 1);
        assert_eq!(state.result(), Some("Chinese"));
    }

    #[test]
    fn composition_cancels_running_work_then_schedules_only_the_committed_change() {
        let config = Config::default();
        let mut harness = Harness::new();
        let mut state = Requests::default();
        state.show_source("old".into(), &config, |r| harness.launch(r));
        let old = harness.latest();
        assert!(state.input(None, true, |d| harness.schedule(d)));
        harness.assert_aborted(0);
        assert_eq!(state.status().active, None);
        assert!(!state.input(Some("still composing".into()), true, |d| {
            harness.schedule(d)
        }));
        assert_eq!(state.source(), "old");
        assert!(state.input(Some("中文".into()), false, |d| harness.schedule(d)));
        assert_eq!(harness.scheduled, [Duration::from_millis(500)]);
        assert_eq!(state.source(), "中文");
        assert!(matches!(
            state.finish(&old, Err("late".into())),
            Finish::Ignored
        ));
        assert!(state.status().error.is_none());
        assert!(state.start(&config, |r| harness.launch(r)));
        assert_eq!(harness.dispatched.len(), 2);
    }

    #[test]
    fn composition_ending_without_a_cache_restarts_waiting_and_clears_failure_or_stop() {
        let config = Config::default();
        let mut harness = Harness::new();
        let mut state = Requests::default();
        state.show_source("hello".into(), &config, |r| harness.launch(r));
        let request = harness.latest();
        accepted_without_history(state.finish(&request, Err("offline".into())));
        assert_eq!(state.status().error, Some("offline"));
        state.input(None, true, |d| harness.schedule(d));
        state.input(None, false, |d| harness.schedule(d));
        assert_eq!(state.status().error, None);
        assert_eq!(harness.scheduled, [Duration::from_millis(500)]);
        state.start(&config, |r| harness.launch(r));
        assert!(state.stop(harness.latest().id()));
        assert!(state.status().stopped);
        state.input(None, true, |d| harness.schedule(d));
        state.input(None, false, |d| harness.schedule(d));
        assert!(!state.status().stopped);
        assert_eq!(harness.scheduled.len(), 2);
    }

    #[test]
    fn stop_and_late_callbacks_cannot_affect_a_replacement_request_or_duplicate_history() {
        let config = Config::default();
        let mut harness = Harness::new();
        let mut state = Requests::default();
        state.show_source("  hello\n".into(), &config, |r| harness.launch(r));
        let old = harness.latest();
        assert!(state.stop(old.id()));
        harness.assert_aborted(0);
        assert!(state.status().stopped);
        assert!(state.can_start());
        assert!(state.start(&config, |r| harness.launch(r)));
        let current = harness.latest();
        assert_ne!(current.id(), old.id());
        assert!(!state.status().stopped);
        assert!(!state.stop(old.id()));
        assert!(matches!(
            state.finish(&old, Err("late".into())),
            Finish::Ignored
        ));
        assert_eq!(state.status().active, Some(current.id()));
        assert_eq!(state.status().error, None);
        harness.assert_running(1);
        let Finish::Accepted {
            history: Some(history),
        } = state.finish(&current, Ok(Completion::Translation("你好".into())))
        else {
            panic!("accepted translation must return history");
        };
        harness.assert_aborted(1);
        assert_eq!(history.kind, HistoryKind::Desk);
        assert_eq!(history.source_text, "  hello\n");
        assert_eq!(history.translated_text, "你好");
        assert_eq!(history.engine.provider, HistoryProvider::Google);
        assert_eq!(history.engine.model_id, None);
        assert!(matches!(
            state.finish(&current, Ok(Completion::Translation("duplicate".into()))),
            Finish::Ignored
        ));
        assert_eq!(state.result(), Some("你好"));
        assert_eq!(state.status().active, None);
    }

    #[test]
    fn every_cancelling_transition_aborts_the_real_pending_task_and_rejects_its_result() {
        for action in [
            "cancel",
            "input",
            "composing",
            "mode",
            "provider",
            "restore",
            "source",
            "stop",
        ] {
            let config = Config::default();
            let mut harness = Harness::new();
            let mut state = Requests::default();
            state.show_source("first".into(), &config, |r| harness.launch(r));
            let old = harness.latest();
            match action {
                "cancel" => state.cancel(),
                "input" => {
                    state.input(Some("second".into()), false, |d| harness.schedule(d));
                }
                "composing" => {
                    state.input(None, true, |d| harness.schedule(d));
                }
                "mode" => {
                    state.switch_mode(Mode::Dictionary, &config, |r| harness.launch(r));
                }
                "provider" => {
                    state.switch_provider(HistoryProvider::Microsoft, None, &config, |r| {
                        harness.launch(r)
                    });
                }
                "restore" => state.restore(&saved()),
                "source" => {
                    state.show_source("second".into(), &config, |r| harness.launch(r));
                }
                "stop" => {
                    assert!(state.stop(old.id()));
                }
                _ => unreachable!(),
            }
            harness.assert_aborted(0);
            let active = state.status().active;
            let cached = state.result().map(str::to_owned);
            assert!(
                matches!(
                    state.finish(&old, Ok(Completion::Translation("late".into()))),
                    Finish::Ignored
                ),
                "{action}"
            );
            assert_eq!(state.status().active, active, "{action}");
            assert_eq!(state.result(), cached.as_deref(), "{action}");
            if harness.dispatched.len() == 2 {
                harness.assert_running(1);
            }
        }
    }

    #[test]
    fn dropping_requests_aborts_the_owned_pending_task() {
        let mut harness = Harness::new();
        {
            let mut state = Requests::default();
            state.show_source("hello".into(), &Config::default(), |r| harness.launch(r));
        }
        harness.assert_aborted(0);
    }

    #[test]
    fn mode_switches_reuse_typed_dictionary_and_translation_caches() {
        let config = Config::default();
        let mut harness = Harness::new();
        let mut state = Requests::default();
        state.show_source("spring".into(), &config, |r| harness.launch(r));
        let translation = harness.latest();
        state.finish(&translation, Ok(Completion::Translation("春天".into())));
        assert!(state.switch_mode(Mode::Dictionary, &config, |r| harness.launch(r)));
        let request = harness.latest();
        assert_eq!(request.mode(), Mode::Dictionary);
        assert_eq!(request.provider(), None);
        assert_eq!(request.model(), None);
        let entry = dictionary("spring", "春天，弹簧");
        let copied = entry.plain_text().to_owned();
        accepted_without_history(state.finish(&request, Ok(Completion::Dictionary(entry))));
        assert_eq!(state.result(), Some(copied.as_str()));
        assert_eq!(
            state.dictionary().unwrap().entry().unwrap().senses[0].meaning,
            "春天，弹簧"
        );
        assert!(state.switch_mode(Mode::Translation, &config, |r| harness.launch(r)));
        assert_eq!(state.result(), Some("春天"));
        assert!(state.switch_mode(Mode::Dictionary, &config, |r| harness.launch(r)));
        assert_eq!(state.result(), Some(copied.as_str()));
        assert!(!state.switch_mode(Mode::Dictionary, &config, |r| harness.launch(r)));
        assert_eq!(harness.dispatched.len(), 2);
        assert!(
            state.switch_provider(HistoryProvider::Microsoft, None, &config, |r| harness
                .launch(r))
        );
        assert_eq!(state.result(), Some(copied.as_str()));
        assert_eq!(harness.dispatched.len(), 2);
        assert!(state.switch_mode(Mode::Translation, &config, |r| harness.launch(r)));
        assert_eq!(
            harness.latest().provider(),
            Some(&HistoryProvider::Microsoft)
        );
        assert_eq!(harness.dispatched.len(), 3);
        assert!(
            !state.switch_provider(HistoryProvider::Microsoft, None, &config, |r| harness
                .launch(r))
        );
        harness.assert_running(2);
    }

    #[test]
    fn wrong_completion_kinds_preserve_the_running_request_and_other_mode_cache() {
        let config = Config::default();
        let mut harness = Harness::new();
        let mut state = Requests::default();
        state.show_source("spring".into(), &config, |r| harness.launch(r));
        let first = harness.latest();
        state.finish(&first, Ok(Completion::Translation("春天".into())));
        state.switch_mode(Mode::Dictionary, &config, |r| harness.launch(r));
        let dictionary_request = harness.latest();
        assert!(matches!(
            state.finish(
                &dictionary_request,
                Ok(Completion::Translation("wrong".into()))
            ),
            Finish::Ignored
        ));
        assert_eq!(state.status().active, Some(dictionary_request.id()));
        assert!(state.dictionary().is_none());
        harness.assert_running(1);
        assert!(state.switch_mode(Mode::Translation, &config, |r| harness.launch(r)));
        harness.assert_aborted(1);
        assert_eq!(state.result(), Some("春天"));
        assert_eq!(harness.dispatched.len(), 2);
        assert!(state.switch_mode(Mode::Dictionary, &config, |r| harness.launch(r)));
        let dictionary_request = harness.latest();
        let entry = dictionary("spring", "春天，弹簧");
        let copied = entry.plain_text().to_owned();
        accepted_without_history(
            state.finish(&dictionary_request, Ok(Completion::Dictionary(entry))),
        );
        state.switch_provider(HistoryProvider::Microsoft, None, &config, |r| {
            harness.launch(r)
        });
        state.switch_mode(Mode::Translation, &config, |r| harness.launch(r));
        let translation_request = harness.latest();
        assert!(matches!(
            state.finish(
                &translation_request,
                Ok(Completion::Dictionary(dictionary("wrong", "wrong")))
            ),
            Finish::Ignored
        ));
        assert_eq!(state.status().active, Some(translation_request.id()));
        assert_eq!(state.dictionary().unwrap().plain_text(), copied);
        assert!(state.result().is_none());
        harness.assert_running(3);
        accepted_without_history(state.finish(&translation_request, Err("retry me".into())));
        assert_eq!(state.status().error, Some("retry me"));
        assert!(state.can_start());
    }

    #[test]
    fn late_dictionary_completion_cannot_replace_the_new_entry_or_its_text() {
        let config = Config::default();
        let mut harness = Harness::new();
        let mut state = Requests::default();
        state.switch_mode(Mode::Dictionary, &config, |r| harness.launch(r));
        state.show_source("spring".into(), &config, |r| harness.launch(r));
        let first = harness.latest();
        state.show_source("summer".into(), &config, |r| harness.launch(r));
        let second = harness.latest();
        assert!(matches!(
            state.finish(
                &first,
                Ok(Completion::Dictionary(dictionary("spring", "春天")))
            ),
            Finish::Ignored
        ));
        harness.assert_running(1);
        let summer = dictionary("summer", "夏天");
        let copied = summer.plain_text().to_owned();
        accepted_without_history(state.finish(&second, Ok(Completion::Dictionary(summer))));
        assert_eq!(state.result(), Some(copied.as_str()));
        assert_eq!(state.dictionary().unwrap().entry().unwrap().word, "summer");
        state.input(Some("autumn".into()), false, |d| harness.schedule(d));
        assert!(state.dictionary().is_none());
        assert!(state.result().is_none());
        assert!(matches!(
            state.finish(
                &second,
                Ok(Completion::Dictionary(dictionary("summer", "late")))
            ),
            Finish::Ignored
        ));
    }

    #[test]
    fn retries_resolve_latest_metadata_for_the_pinned_model_and_history_uses_dispatch_snapshot() {
        let mut config = Config {
            translation_provider: HistoryProvider::Ai,
            ..Default::default()
        };
        let mut other = config.models[0].clone();
        other.id = "other".into();
        config.models.push(other);
        let mut harness = Harness::new();
        let mut state = Requests::default();
        state.show_source("one".into(), &config, |r| harness.launch(r));
        let first = harness.latest();
        let dispatched = first.model().unwrap().clone();
        assert_eq!(state.model_id(), Some("default-1"));
        accepted_without_history(state.finish(&first, Err("offline".into())));
        assert_eq!(state.status().error, Some("offline"));
        config.active_model_id = "other".into();
        config.translation_provider = HistoryProvider::Google;
        config.models[0].name = "Updated model".into();
        config.models[0].base_url = "https://updated.example/v1".into();
        config.models[0].model = "updated-model".into();
        assert!(state.start(&config, |r| harness.launch(r)));
        let retry = harness.latest();
        assert_eq!(retry.provider(), Some(&HistoryProvider::Ai));
        let model = retry.model().unwrap();
        assert_eq!(model.id, dispatched.id);
        assert_eq!(model.name, "Updated model");
        assert_eq!(model.base_url, "https://updated.example/v1");
        assert_eq!(model.model, "updated-model");
        assert_eq!(state.status().error, None);
        config.models[0].name = "Changed after dispatch".into();
        let Finish::Accepted {
            history: Some(history),
        } = state.finish(&retry, Ok(Completion::Translation("一".into())))
        else {
            panic!("missing accepted history");
        };
        assert_eq!(
            history.engine.model_id.as_deref(),
            Some(dispatched.id.as_str())
        );
        assert_eq!(history.engine.model_name.as_deref(), Some("Updated model"));
        assert_eq!(history.engine.provider, HistoryProvider::Ai);
        assert!(!state.start(&config, |r| harness.launch(r)));
        assert_eq!(state.provider(&config), HistoryProvider::Ai);
        assert_eq!(state.result(), Some("一"));
        assert_eq!(first.model().unwrap().name, dispatched.name);
        state.input(Some("two".into()), false, |d| harness.schedule(d));
        assert_eq!(state.model_id(), None);
        assert_eq!(state.provider(&config), HistoryProvider::Google);
        state.start(&config, |r| harness.launch(r));
        assert_eq!(harness.latest().provider(), Some(&HistoryProvider::Google));
        assert_eq!(harness.latest().model(), None);
    }

    #[test]
    fn explicit_model_choice_is_pinned_but_deleted_models_never_fall_back() {
        let mut config = Config {
            translation_provider: HistoryProvider::Ai,
            ..Default::default()
        };
        let mut other = config.models[0].clone();
        other.id = "other".into();
        config.models.push(other);
        let mut harness = Harness::new();
        let mut state = Requests::default();
        state.show_source("one".into(), &config, |r| harness.launch(r));
        assert!(
            state.switch_provider(HistoryProvider::Ai, Some("other".into()), &config, |r| {
                harness.launch(r)
            })
        );
        let chosen = harness.latest();
        assert_eq!(chosen.model().unwrap().id, "other");
        assert!(
            !state.switch_provider(HistoryProvider::Ai, Some("other".into()), &config, |r| {
                harness.launch(r)
            })
        );
        accepted_without_history(state.finish(&chosen, Err("offline".into())));
        config.models.pop();
        state.start(&config, |r| harness.launch(r));
        let missing = harness.latest();
        assert_eq!(missing.provider(), Some(&HistoryProvider::Ai));
        assert_eq!(missing.model(), None);
        assert_eq!(state.model_id(), Some("other"));
        accepted_without_history(state.finish(&missing, Err("请先配置 AI 模型".into())));
        state.input(Some("two".into()), false, |d| harness.schedule(d));
        state.start(&config, |r| harness.launch(r));
        assert_eq!(harness.latest().model().unwrap().id, "default-1");
    }

    #[test]
    fn history_restore_clears_composition_failure_stop_and_dictionary_without_relaunching() {
        let config = Config::default();
        let mut harness = Harness::new();
        let mut state = Requests::default();
        state.switch_mode(Mode::Dictionary, &config, |r| harness.launch(r));
        state.show_source("spring".into(), &config, |r| harness.launch(r));
        let dictionary_request = harness.latest();
        state.finish(
            &dictionary_request,
            Ok(Completion::Dictionary(dictionary("spring", "春天"))),
        );
        state.input(None, true, |d| harness.schedule(d));
        state.restore(&saved());
        assert_eq!(state.source(), "  saved source\n");
        assert_eq!(state.result(), Some("已保存"));
        assert_eq!(state.mode(), Mode::Translation);
        assert_eq!(state.provider(&config), HistoryProvider::Ai);
        assert_eq!(state.model_id(), Some("saved-model"));
        assert!(state.dictionary().is_none());
        assert!(!state.status().composing);
        assert!(!state.status().stopped);
        assert_eq!(state.status().error, None);
        assert_eq!(state.status().active, None);
        assert!(!state.start(&config, |r| harness.launch(r)));
        assert_eq!(harness.dispatched.len(), 1);
        state.input(Some("new".into()), false, |d| harness.schedule(d));
        state.start(&config, |r| harness.launch(r));
        assert!(harness.latest().id() > dictionary_request.id());
        assert_eq!(harness.latest().provider(), Some(&HistoryProvider::Google));
        assert_eq!(state.model_id(), None);
        let failed = harness.latest();
        accepted_without_history(state.finish(&failed, Err("offline".into())));
        assert_eq!(state.status().error, Some("offline"));
        let dispatches = harness.dispatched.len();
        state.restore(&saved());
        assert_eq!(state.status().error, None);
        assert_eq!(state.result(), Some("已保存"));
        assert_eq!(harness.dispatched.len(), dispatches);

        state.input(Some("stop before restore".into()), false, |d| {
            harness.schedule(d)
        });
        state.start(&config, |r| harness.launch(r));
        assert!(state.stop(harness.latest().id()));
        assert!(state.status().stopped);
        let dispatches = harness.dispatched.len();
        state.restore(&saved());
        assert!(!state.status().stopped);
        assert_eq!(state.status().active, None);
        assert_eq!(state.result(), Some("已保存"));
        assert_eq!(harness.dispatched.len(), dispatches);
    }

    #[test]
    fn ordinary_cancel_preserves_failure_or_stop_but_new_committed_input_clears_them() {
        let config = Config::default();
        let mut harness = Harness::new();
        let mut state = Requests::default();
        state.show_source("one".into(), &config, |r| harness.launch(r));
        let failed = harness.latest();
        accepted_without_history(state.finish(&failed, Err("offline".into())));
        state.cancel();
        assert_eq!(state.status().error, Some("offline"));
        state.input(Some("two".into()), false, |d| harness.schedule(d));
        assert_eq!(state.status().error, None);
        state.start(&config, |r| harness.launch(r));
        state.stop(harness.latest().id());
        state.cancel();
        assert!(state.status().stopped);
        state.input(Some("three".into()), false, |d| harness.schedule(d));
        assert!(!state.status().stopped);
    }
}
