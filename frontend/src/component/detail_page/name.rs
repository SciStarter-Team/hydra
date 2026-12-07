//! A project's or an event's name, as their forms hold it, as orrery's
//! `detail::form::check::check_name` does.

use std::borrow::Cow;

/// The most characters (code points) a project's or an event's name may
/// have. As orrery's `NAME_LIMIT`.
pub const NAME_LIMIT: usize = 80;

/// What's wrong with a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameProblem {
    /// There's none.
    Missing,

    /// It's longer than [`NAME_LIMIT`].
    TooLong,
}

impl NameProblem {
    /// What's wrong with `name`, if anything. Only a new name or a
    /// `changed` one is held to the limit, so that a longer name saved
    /// before there was one can be kept as it is; it's still needed.
    pub fn of(name: &str, changed: bool) -> Option<NameProblem> {
        let name = name.trim();
        if name.is_empty() {
            Some(NameProblem::Missing)
        } else if changed && name.chars().count() > NAME_LIMIT {
            Some(NameProblem::TooLong)
        } else {
            None
        }
    }

    /// What the form says of it, `missing` being its own words for a name
    /// not given.
    pub fn message(self, missing: &'static str) -> Cow<'static, str> {
        match self {
            NameProblem::Missing => Cow::Borrowed(missing),
            NameProblem::TooLong => Cow::Owned(format!(
                "Shorten the name to {NAME_LIMIT} characters or fewer."
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn a_name_is_needed_and_a_new_one_held_to_the_limit_in_characters() {
        let longest = "n".repeat(NAME_LIMIT);
        let longer = "n".repeat(NAME_LIMIT + 1);

        check!(NameProblem::of("  ", true) == Some(NameProblem::Missing));
        check!(NameProblem::of(&longest, true) == None);
        check!(NameProblem::of(&format!("  {longest}  "), true) == None);
        check!(NameProblem::of(&"é".repeat(NAME_LIMIT), true) == None);
        check!(NameProblem::of(&longer, true) == Some(NameProblem::TooLong));
        check!(
            NameProblem::TooLong.message("Name it.")
                == "Shorten the name to 80 characters or fewer."
        );
        check!(NameProblem::Missing.message("Name it.") == "Name it.");

        // A longer name saved before there was a limit is kept unchanged,
        // but it's still needed.
        check!(NameProblem::of(&longer, false) == None);
        check!(NameProblem::of("", false) == Some(NameProblem::Missing));
    }
}
