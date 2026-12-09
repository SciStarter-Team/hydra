//! The words the event and project forms use for what they both ask, so the
//! two say the same things the same way: what each field is called, the
//! help under it, and the problems told of it, as orrery's
//! `detail::form::words` has them. Where the two differ, it's in what's said
//! of an event or a project, not in how.
//!
//! Who can take part is asked alike of both too, in [`crate::audience`]'s
//! words.

use crate::rewrite::Described;

/// What the name's field shows while it's empty.
pub const fn name_hint(of: Described) -> &'static str {
    match of {
        Described::Event => "Enter event name",
        Described::Project => "Enter project name",
    }
}

/// The problem with a missing name.
pub const fn name_missing(of: Described) -> &'static str {
    match of {
        Described::Event => "Enter a name for your event.",
        Described::Project => "Enter a name for your project.",
    }
}

/// The cover image's title.
pub const fn image_label(of: Described) -> &'static str {
    match of {
        Described::Event => "Event cover image",
        Described::Project => "Project cover image",
    }
}

/// The problem with a missing cover image.
pub const fn image_missing(of: Described) -> &'static str {
    match of {
        Described::Event => "Add a cover image for your event.",
        Described::Project => "Add a cover image for your project.",
    }
}

/// The description's title.
pub const fn description_label(of: Described) -> &'static str {
    match of {
        Described::Event => "Event description",
        Described::Project => "Project description",
    }
}

/// The help under the description: what to tell in it.
pub const fn description_help(of: Described) -> &'static str {
    match of {
        Described::Event => {
            "What is your event about? What will people learn or do? Why should they attend? Include anything people need to know to take part, such as where to meet or what to bring."
        }
        Described::Project => {
            "What is your project about? What will people learn or do? Why should they take part? Include what their contributions are used for."
        }
    }
}

/// What the description shows while it's empty: one told as its help asks.
pub const fn description_hint(of: Described) -> &'static str {
    match of {
        Described::Event => {
            "e.g., Band songbirds with our naturalists and see how it tracks their migration. Wear closed-toe shoes."
        }
        Described::Project => {
            "e.g., Count the bees and butterflies in your garden and learn which flowers they visit. Your counts help researchers track pollinator decline."
        }
    }
}

/// The problem with a missing description.
pub const fn description_missing(of: Described) -> &'static str {
    match of {
        Described::Event => "Add a description of your event.",
        Described::Project => "Add a description of your project.",
    }
}

/// The title of the organization behind it (`presenter`).
pub const PRESENTER_LABEL: &str = "Host organization";

/// The help under the organization behind it.
pub const fn presenter_help(of: Described) -> &'static str {
    match of {
        Described::Event => "Who is hosting this event? This information will appear publicly.",
        Described::Project => "Who runs this project? This information will appear publicly.",
    }
}

/// The webpage's title (`url`).
pub const fn webpage_label(of: Described) -> &'static str {
    match of {
        Described::Event => "Event webpage",
        Described::Project => "Project webpage",
    }
}

/// The help under the webpage.
pub const fn webpage_help(of: Described) -> &'static str {
    match of {
        Described::Event => "Link to the official webpage with more information about this event.",
        Described::Project => {
            "Link to the official webpage with more information about this project."
        }
    }
}

/// The help under the tags.
pub const fn tags_help(of: Described) -> &'static str {
    match of {
        Described::Event => {
            "Add keywords that help people find your event, such as birds, stargazing, or water quality. Press Enter or type a comma after each one."
        }
        Described::Project => {
            "Add keywords that help people find your project, such as birds, stargazing, or water quality. Press Enter or type a comma after each one."
        }
    }
}

/// What the field that adds a tag shows while it's empty: one not among
/// those its help names.
pub const TAG_HINT: &str = "e.g., pollinators";

/// What's said by the button that submits a new one.
pub const fn review_note(of: Described) -> &'static str {
    match of {
        Described::Event => {
            "Once you submit your event, SciStarter staff will review it before publishing it on the public calendar."
        }
        Described::Project => {
            "Once you submit your project, SciStarter staff will review it before publishing it in the Project Finder."
        }
    }
}
