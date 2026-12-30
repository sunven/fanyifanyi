use fanyi_core::{Config, DictionaryResult, HistoryProvider, Model};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Translation,
    Dictionary,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub id: u64,
    pub mode: Mode,
    pub source: String,
    pub provider: Option<HistoryProvider>,
}

#[derive(Clone, Debug)]
pub enum Completion {
    Translation(String),
    Dictionary(DictionaryResult),
}

#[derive(Default)]
pub struct Requests {
    pub mode: Mode,
    pub source: String,
    pub provider: Option<HistoryProvider>,
    pub model_id: Option<String>,
    pub active: Option<Request>,
    pub translation: Option<String>,
    pub dictionary: Option<DictionaryResult>,
    next_id: u64,
}

impl Requests {
    pub fn is_active(&self, id: u64) -> bool {
        self.active.as_ref().map(|request| request.id) == Some(id)
    }

    pub fn edit(&mut self, text: String) -> bool {
        if self.source == text {
            return false;
        }
        *self = Self {
            source: text,
            mode: self.mode,
            next_id: self.next_id,
            ..Self::default()
        };
        true
    }

    pub fn restore(
        &mut self,
        source: String,
        translation: String,
        provider: HistoryProvider,
        model_id: Option<String>,
    ) {
        *self = Self {
            source,
            translation: Some(translation),
            provider: Some(provider),
            model_id,
            next_id: self.next_id,
            ..Self::default()
        };
    }

    pub fn model<'a>(&mut self, config: &'a Config) -> Option<&'a Model> {
        if self.mode != Mode::Translation || self.provider != Some(HistoryProvider::Ai) {
            return None;
        }
        let id = self
            .model_id
            .get_or_insert_with(|| config.active_model_id.clone());
        config.models.iter().find(|model| model.id == *id)
    }

    pub fn result(&self) -> Option<&str> {
        match self.mode {
            Mode::Translation => self.translation.as_deref(),
            Mode::Dictionary => self.dictionary.as_ref().map(DictionaryResult::plain_text),
        }
    }

    pub fn can_begin(&self, composing: bool) -> bool {
        !composing
            && self.active.is_none()
            && self.result().is_none()
            && !self.source.trim().is_empty()
    }

    pub fn begin(&mut self, composing: bool, default: HistoryProvider) -> Option<Request> {
        if !self.can_begin(composing) {
            return None;
        }
        self.next_id += 1;
        let request = Request {
            id: self.next_id,
            mode: self.mode,
            source: self.source.clone(),
            provider: if self.mode == Mode::Translation {
                Some(self.provider.get_or_insert(default).clone())
            } else {
                None
            },
        };
        self.active = Some(request.clone());
        Some(request)
    }

    pub fn finish(&mut self, request: &Request, result: Option<Completion>) -> bool {
        if self.active.as_ref() != Some(request) || self.mode != request.mode {
            return false;
        }
        match (request.mode, result) {
            (Mode::Translation, Some(Completion::Translation(text))) => {
                self.translation = Some(text);
            }
            (Mode::Dictionary, Some(Completion::Dictionary(entry))) => {
                self.dictionary = Some(entry);
            }
            (Mode::Translation, None) => self.translation = None,
            (Mode::Dictionary, None) => self.dictionary = None,
            _ => return false,
        }
        self.active = None;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fanyi_core::{DictionaryEntry, DictionarySense};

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

    #[test]
    fn temporary_ai_model_is_pinned_for_retries_and_reset_for_new_text() {
        let mut config = fanyi_core::Config::default();
        let mut other = config.models[0].clone();
        other.id = "other".into();
        config.models.push(other);
        let mut state = Requests::default();
        state.edit("one".into());
        let first = state.begin(false, HistoryProvider::Ai).unwrap();
        assert_eq!(state.model(&config).unwrap().id, "default-1");
        config.active_model_id = "other".into();
        state.finish(&first, None);
        assert_eq!(state.model(&config).unwrap().id, "default-1");
        state.model_id = Some("other".into());
        config.active_model_id = "default-1".into();
        assert_eq!(state.model(&config).unwrap().id, "other");
        config.models.pop();
        assert!(state.model(&config).is_none());
        state.edit("two".into());
        state.begin(false, HistoryProvider::Ai).unwrap();
        assert_eq!(state.model(&config).unwrap().id, "default-1");
    }

    #[test]
    fn submit_is_available_only_for_committed_input_without_a_pending_or_cached_result() {
        let mut state = Requests::default();
        state.edit("   ".into());
        assert!(!state.can_begin(false));
        state.edit("word".into());
        assert!(!state.can_begin(true));
        assert!(state.can_begin(false));
        let request = state.begin(false, HistoryProvider::Google).unwrap();
        assert!(!state.can_begin(false));
        state.finish(&request, None);
        assert!(state.can_begin(false));
        let request = state.begin(false, HistoryProvider::Google).unwrap();
        state.finish(&request, Some(Completion::Translation("单词".into())));
        assert!(!state.can_begin(false));
        state.mode = Mode::Dictionary;
        assert!(state.can_begin(false));
    }

    #[test]
    fn composition_and_immediate_submit_do_not_duplicate_requests() {
        let mut state = Requests::default();
        state.edit("中文".into());
        assert!(state.begin(true, HistoryProvider::Google).is_none());
        let request = state.begin(false, HistoryProvider::Google).unwrap();
        assert!(state.begin(false, HistoryProvider::Google).is_none());
        assert!(state.finish(&request, Some(Completion::Translation("Chinese".into()))));
        assert!(state.begin(false, HistoryProvider::Google).is_none());
    }

    #[test]
    fn new_source_rejects_late_results_and_resets_temporary_engine() {
        let mut state = Requests::default();
        state.edit("one".into());
        state.provider = Some(HistoryProvider::Microsoft);
        let one = state.begin(false, HistoryProvider::Google).unwrap();
        state.edit("two".into());
        let two = state.begin(false, HistoryProvider::Google).unwrap();
        assert_eq!(two.provider, Some(HistoryProvider::Google));
        assert!(!state.finish(&one, Some(Completion::Translation("一".into()))));
        assert!(state.finish(&two, Some(Completion::Translation("二".into()))));
        assert_eq!(state.result(), Some("二"));
    }

    #[test]
    fn stop_button_id_cannot_match_a_replacement_request() {
        let mut state = Requests::default();
        state.edit("first".into());
        let first = state.begin(false, HistoryProvider::Google).unwrap();
        state.active = None;

        state.edit("second".into());
        let second = state.begin(false, HistoryProvider::Google).unwrap();

        assert_ne!(first.id, second.id);
        assert!(!state.is_active(first.id));
        assert!(state.is_active(second.id));
    }

    #[test]
    fn opening_history_cancels_a_request_and_restores_the_saved_result() {
        let mut state = Requests::default();
        state.edit("recent".into());
        let pending = state.begin(false, HistoryProvider::Google).unwrap();
        state.restore(
            "hello".into(),
            "你好".into(),
            HistoryProvider::Ai,
            Some("saved".into()),
        );
        assert_eq!(state.model_id.as_deref(), Some("saved"));
        assert!(!state.finish(&pending, Some(Completion::Translation("迟到的结果".into()))));
        assert!(!state.edit("hello".into()));
        assert!(state.begin(false, HistoryProvider::Google).is_none());
        assert_eq!(state.result(), Some("你好"));
        assert_eq!(state.provider, Some(HistoryProvider::Ai));
        state.edit("new".into());
        assert!(state.begin(false, HistoryProvider::Google).is_some());
        assert_eq!(state.provider, Some(HistoryProvider::Google));
    }

    #[test]
    fn changing_the_default_keeps_the_current_translation_and_its_provider() {
        let mut state = Requests::default();
        state.edit("hello".into());
        let request = state.begin(false, HistoryProvider::Ai).unwrap();
        assert_eq!(request.provider, Some(HistoryProvider::Ai));
        assert!(state.finish(&request, Some(Completion::Translation("你好".into()))));
        assert!(state.begin(false, HistoryProvider::Google).is_none());
        assert_eq!(state.result(), Some("你好"));
        assert_eq!(state.provider, Some(HistoryProvider::Ai));
        state.edit("new".into());
        assert_eq!(
            state
                .begin(false, HistoryProvider::Google)
                .unwrap()
                .provider,
            Some(HistoryProvider::Google)
        );
    }

    #[test]
    fn switching_mode_reuses_each_completed_result() {
        let mut state = Requests::default();
        state.edit("spring".into());
        let translation = state.begin(false, HistoryProvider::Google).unwrap();
        state.finish(&translation, Some(Completion::Translation("春天".into())));
        state.mode = Mode::Dictionary;
        let request = state.begin(false, HistoryProvider::Google).unwrap();
        assert_eq!(request.mode, Mode::Dictionary);
        assert_eq!(request.provider, None);
        let entry = dictionary("spring", "春天，弹簧");
        let copied = entry.plain_text().to_owned();
        assert!(state.finish(&request, Some(Completion::Dictionary(entry))));
        state.mode = Mode::Translation;
        assert_eq!(state.result(), Some("春天"));
        assert!(state.begin(false, HistoryProvider::Google).is_none());
        state.mode = Mode::Dictionary;
        assert_eq!(state.result(), Some(copied.as_str()));
        assert!(state.begin(false, HistoryProvider::Google).is_none());
        let entry = state.dictionary.as_ref().unwrap().entry().unwrap();
        assert_eq!(entry.word, "spring");
        assert_eq!(entry.senses[0].meaning, "春天，弹簧");
    }

    #[test]
    fn wrong_completion_kind_keeps_the_request_and_both_caches_intact() {
        for mode in [Mode::Translation, Mode::Dictionary] {
            let mut state = Requests::default();
            state.edit("spring".into());
            state.mode = mode;
            let wrong = match mode {
                Mode::Translation => {
                    state.dictionary = Some(dictionary("spring", "已有词条"));
                    Completion::Dictionary(dictionary("spring", "错误词条"))
                }
                Mode::Dictionary => {
                    state.translation = Some("已有翻译".into());
                    Completion::Translation("错误翻译".into())
                }
            };
            let translation = state.translation.clone();
            let dictionary = state
                .dictionary
                .as_ref()
                .map(|result| result.plain_text().to_owned());
            let request = state.begin(false, HistoryProvider::Google).unwrap();
            assert!(!state.finish(&request, Some(wrong)));
            assert_eq!(state.active.as_ref(), Some(&request));
            assert_eq!(state.translation, translation);
            assert_eq!(
                state.dictionary.as_ref().map(DictionaryResult::plain_text),
                dictionary.as_deref()
            );
            assert!(state.result().is_none());
            assert!(state.finish(&request, None));
            assert!(state.can_begin(false));
        }
    }

    #[test]
    fn completion_for_a_different_current_mode_does_not_change_the_request() {
        let mut state = Requests::default();
        state.edit("spring".into());
        let request = state.begin(false, HistoryProvider::Google).unwrap();
        state.mode = Mode::Dictionary;
        assert!(!state.finish(&request, Some(Completion::Translation("春天".into()))));
        assert_eq!(state.active.as_ref(), Some(&request));
        assert!(state.translation.is_none());
        assert!(state.dictionary.is_none());
        assert!(!state.finish(&request, None));
        assert_eq!(state.active.as_ref(), Some(&request));
    }

    #[test]
    fn late_dictionary_completion_cannot_replace_the_new_entry_or_its_text() {
        let mut state = Requests {
            mode: Mode::Dictionary,
            ..Default::default()
        };
        state.edit("spring".into());
        let first = state.begin(false, HistoryProvider::Google).unwrap();
        state.edit("summer".into());
        let second = state.begin(false, HistoryProvider::Google).unwrap();
        assert!(!state.finish(
            &first,
            Some(Completion::Dictionary(dictionary("spring", "春天")))
        ));
        assert_eq!(state.active.as_ref(), Some(&second));
        assert!(state.dictionary.is_none());
        let summer = dictionary("summer", "夏天");
        let copied = summer.plain_text().to_owned();
        assert!(state.finish(&second, Some(Completion::Dictionary(summer))));
        assert!(!state.finish(
            &first,
            Some(Completion::Dictionary(dictionary("spring", "春天")))
        ));
        assert_eq!(state.result(), Some(copied.as_str()));
        assert_eq!(
            state.dictionary.as_ref().unwrap().entry().unwrap().word,
            "summer"
        );
    }

    #[test]
    fn editing_or_restoring_history_clears_dictionary_entry_and_copy_together() {
        let mut state = Requests {
            mode: Mode::Dictionary,
            ..Default::default()
        };
        state.edit("spring".into());
        let request = state.begin(false, HistoryProvider::Google).unwrap();
        assert!(state.finish(
            &request,
            Some(Completion::Dictionary(dictionary("spring", "春天")))
        ));
        state.edit("summer".into());
        assert!(state.dictionary.is_none());
        assert!(state.result().is_none());
        let request = state.begin(false, HistoryProvider::Google).unwrap();
        assert!(state.finish(
            &request,
            Some(Completion::Dictionary(dictionary("summer", "夏天")))
        ));
        state.restore(
            "saved".into(),
            "已保存".into(),
            HistoryProvider::Microsoft,
            None,
        );
        assert!(state.dictionary.is_none());
        assert_eq!(state.mode, Mode::Translation);
        assert_eq!(state.result(), Some("已保存"));
        assert!(!state.finish(
            &request,
            Some(Completion::Dictionary(dictionary("summer", "迟到词条")))
        ));
        assert_eq!(state.result(), Some("已保存"));
    }
}
