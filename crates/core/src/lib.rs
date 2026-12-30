mod data;
mod engine;
pub use data::*;
pub use engine::{
    DictionaryEntry, DictionaryForm, DictionaryPhrase, DictionaryRelatedWords, DictionaryResult,
    DictionarySense, DictionarySynonyms, Translator,
};
