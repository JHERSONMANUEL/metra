//! Errors of the assistants, put in words only when shown: the core says which problem happened
//! and with what data (`AiError`, `ProfileError`); this file says it in the user's language.

use bix_core::ia::{AiError, profile::ProfileError};

use crate::conexion::error::rule_in_words;

/// What a proposal says beside its preview: the model's notes, then how many of its changes BIX
/// left out (they are not valid). Empty when there is nothing to say.
pub fn notes_in_words(notes: &str, dropped: usize) -> String {
    let mut words = notes.trim().to_owned();
    if dropped > 0 {
        if !words.is_empty() {
            words.push(' ');
        }
        words.push_str(&t!("ai.dropped", count = dropped));
    }
    words
}

/// Why an assistant gave no proposal, in the user's language.
pub fn ai_in_words(error: &AiError) -> String {
    match error {
        AiError::Network(detail) => t!("ai.network", detail = detail).into(),
        AiError::Api { status, message } => t!("ai.api", status = status, message = message).into(),
        AiError::ClaudeCode(detail) => t!("ai.claude_code", detail = detail).into(),
        AiError::Refused => t!("ai.refused").into(),
        AiError::Truncated => t!("ai.truncated").into(),
        AiError::Format(detail) => t!("ai.format", detail = detail).into(),
        AiError::MissingActions => t!("ai.missing_actions").into(),
        AiError::Rule(rule) => rule_in_words(rule),
        AiError::Profile(profile) => profile_in_words(profile),
    }
}

/// A profile (assistant YAML) that does not load, in the user's language.
pub fn profile_in_words(error: &ProfileError) -> String {
    match error {
        ProfileError::UnknownAssistant(id) => t!("profile.unknown", id = id).into(),
        ProfileError::Yaml(detail) => t!("profile.yaml", detail = detail).into(),
        ProfileError::File { path, problem } => t!("profile.in_file", path = path, problem = profile_in_words(problem)).into(),
        ProfileError::SharedMissing(file) => t!("profile.shared_missing", file = file).into(),
        ProfileError::Effort(value) => t!("profile.effort", value = value).into(),
        ProfileError::NoOperations => t!("profile.no_operations").into(),
        ProfileError::NoSystem => t!("profile.no_system").into(),
        ProfileError::NoRealMode => t!("profile.no_real_mode").into(),
        ProfileError::WebWithoutWeb => t!("profile.web_without_web").into(),
        ProfileError::WebValue(value) => t!("profile.web_value", value = value).into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_say_what_was_left_out() {
        assert_eq!(notes_in_words("  ", 0), "");
        assert_eq!(notes_in_words(" Revisar. ", 0), "Revisar.");
        // The count is worded in whichever language is active (tests share it): only its shape is checked.
        let both = notes_in_words("Revisar.", 2);
        assert!(both.starts_with("Revisar. ") && both.contains('2'), "{both}");
        assert!(notes_in_words("", 3).contains('3'));
    }
}
