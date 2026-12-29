//! The user's side questions, `/btw …`: asked in a thread of their own under the one they
//! are about, which goes on undisturbed.

/// How a side question starts.
const COMMAND: &str = "/btw";

/// The side question `message` is, when it is one; empty when it only asks for the thread
/// those are asked in.
pub fn question_in(message: &str) -> Option<&str> {
    let question = message.trim().strip_prefix(COMMAND)?;
    (question.is_empty() || question.starts_with(char::is_whitespace)).then(|| question.trim_start())
}

/// What is typed to ask `question`, for one that could not be asked.
pub fn typed(question: &str) -> String {
    format!("{COMMAND} {question}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_side_question_is_what_follows_the_command() {
        assert_eq!(question_in(" /btw why a mutex? "), Some("why a mutex?"));
        assert_eq!(question_in("/btw\n\nfn pasted() {}"), Some("fn pasted() {}"));
        assert_eq!(question_in("/btw"), Some(""));
        assert_eq!(question_in(&typed("why?")), Some("why?"));
    }

    #[test]
    fn other_messages_are_not_side_questions() {
        assert_eq!(question_in("/btwo"), None);
        assert_eq!(question_in("what does /btw do"), None);
    }
}
