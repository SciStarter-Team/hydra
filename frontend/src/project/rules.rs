//! The checks a project's own form, and its page's editors, hold what a person
//! writes to, as orrery's project forms do (`SciStarter.project_summary_problem`).

/// The most characters (code points) a project's goal, or its task, may have:
/// each is meant to be a short sentence. As orrery's
/// `SciStarter.PROJECT_SUMMARY_LIMIT`.
pub const SUMMARY_LIMIT: usize = 64;

/// One of the two short sentences that sum a project up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Summary {
    /// What the project's science is for.
    Goal,
    /// What a participant does to help.
    Task,
}

impl Summary {
    /// The summary a project field is, if it is one.
    pub fn of_field(field: &str) -> Option<Self> {
        match field {
            "goal" => Some(Summary::Goal),
            "task" => Some(Summary::Task),
            _ => None,
        }
    }

    /// The name of the project form's control, and of the project's field.
    pub fn field(self) -> &'static str {
        match self {
            Summary::Goal => "goal",
            Summary::Task => "task",
        }
    }

    /// Why `value` can't be saved as this summary, or `None` when it can.
    /// Every project has one. One left as it was `stored` is kept however
    /// long it is, since an import may have made it longer; a new project's
    /// (`stored` is `None`) and a changed one are held to [`SUMMARY_LIMIT`],
    /// counted in characters.
    pub fn problem(self, value: &str, stored: Option<&str>) -> Option<String> {
        let text = value.trim();
        if text.is_empty() {
            return Some(
                match self {
                    Summary::Goal => "What is the project's goal?",
                    Summary::Task => "What does a participant do to help the project?",
                }
                .to_string(),
            );
        }
        if stored.is_some_and(|stored| stored.trim() == text) {
            return None;
        }
        (text.chars().count() > SUMMARY_LIMIT).then(|| {
            format!(
                "Please enter a shorter description of the {} ({SUMMARY_LIMIT} characters)",
                self.field()
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn a_goal_and_a_task_are_required() {
        check!(Summary::Goal.problem(" ", None).as_deref() == Some("What is the project's goal?"));
        check!(
            Summary::Task.problem("", Some("")).as_deref()
                == Some("What does a participant do to help the project?")
        );
    }

    #[test]
    fn a_new_summary_is_held_to_the_limit_in_characters() {
        let at_limit = "é".repeat(SUMMARY_LIMIT);
        check!(Summary::Goal.problem(&at_limit, None).is_none());
        check!(
            Summary::Task
                .problem(&format!("{at_limit}!"), None)
                .as_deref()
                == Some("Please enter a shorter description of the task (64 characters)")
        );
    }

    #[test]
    fn a_long_summary_is_kept_until_it_changes() {
        let long = "x".repeat(SUMMARY_LIMIT + 1);
        check!(Summary::Goal.problem(&long, Some(&long)).is_none());
        check!(
            Summary::Goal
                .problem(&format!("{long} "), Some(&long))
                .is_none()
        );
        check!(
            Summary::Goal
                .problem(&format!("{long}y"), Some(&long))
                .is_some()
        );
        check!(Summary::Goal.problem("Count birds", Some(&long)).is_none());
    }
}
