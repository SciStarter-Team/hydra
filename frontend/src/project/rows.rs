//! The rows of details under a project's description, gathered under
//! headings ([`Section`]), which its page and its Markdown both write, in
//! the project form's words, so that what a project gave reads the same
//! wherever it's shown, as orrery's `project::rows` gathers them.

use super::detail::ProjectDetail;
use crate::{
    add::words::webpage_label,
    component::detail_page::{
        link::{Link, To},
        long_date,
    },
    rewrite::Described,
    search::link::FinderLink,
};

/// A row: what it is, and the project's answer.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub label: &'static str,
    pub value: Shown,
}

/// How an answer is shown.
#[derive(Debug, Clone, PartialEq)]
pub enum Shown {
    Text(String),

    /// Text the project wrote: as HTML that's safe to show, and as
    /// Markdown.
    Prose {
        html: String,
        markdown: String,
    },

    /// Links in a line, between commas.
    Links(Vec<Link>),

    /// Choices and tags, as chips ([`Chips`](crate::component::detail_page::link::Chips)).
    Chips(Vec<Link>),

    /// Links, or names without one, a line each.
    List(Vec<Link>),

    /// A web address, shown as itself.
    Address(String),

    /// When the page last changed and who changed it, as staff are told,
    /// who can open the history of the edits to it.
    LastChanged(String),
}

/// A cost in US dollars, which the form asks for: thousands set apart, and
/// cents only when there are some.
pub fn dollars(amount: f64) -> String {
    let cents = (amount.abs() * 100.0).round() as u64;
    let sign = if amount < 0.0 && cents > 0 { "-" } else { "" };
    let digits = (cents / 100).to_string();
    let mut whole = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            whole.push(',');
        }
        whole.push(digit);
    }
    match cents % 100 {
        0 => format!("{sign}${whole}"),
        cents => format!("{sign}${whole}.{cents:02}"),
    }
}

/// The headings a project's rows are gathered under, in the page's order:
/// what taking part takes, where to learn more, what else on SciStarter
/// goes with it, what becomes of its data, how to find more like it, and,
/// last and in small print, the record of the listing itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Needs,
    LearnMore,
    Related,
    Data,
    Discover,
    Record,
}

impl Section {
    pub const ALL: [Section; 6] = [
        Section::Needs,
        Section::LearnMore,
        Section::Related,
        Section::Data,
        Section::Discover,
        Section::Record,
    ];

    pub fn heading(self) -> &'static str {
        match self {
            Section::Needs => "What you'll need",
            Section::LearnMore => "Learn more",
            Section::Related => "Related on SciStarter",
            Section::Data => "Data and results",
            Section::Discover => "Find more like this",
            Section::Record => "About this listing",
        }
    }

    /// The id of its heading on the page.
    pub fn id(self) -> &'static str {
        match self {
            Section::Needs => "project-needs",
            Section::LearnMore => "project-learn-more",
            Section::Related => "project-related-links",
            Section::Data => "project-data",
            Section::Discover => "project-discover",
            Section::Record => "project-record",
        }
    }
}

/// A section's rows.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub section: Section,
    pub rows: Vec<Row>,
}

impl ProjectDetail {
    /// The rows a visitor is shown at `now`, who is `staff` or not, under
    /// their headings: those with rows, in order.
    pub fn groups(&self, staff: bool, now: jiff::Timestamp) -> Vec<Group> {
        Section::ALL
            .into_iter()
            .map(|section| Group {
                section,
                rows: self.rows_of(section, staff, now),
            })
            .filter(|group| !group.rows.is_empty())
            .collect()
    }

    /// The rows under `section`.
    fn rows_of(&self, section: Section, staff: bool, now: jiff::Timestamp) -> Vec<Row> {
        let mut rows: Vec<Row> = Vec::new();
        let mut row = |label: &'static str, value: Shown| rows.push(Row { label, value });

        match section {
            Section::Needs => {
                if let Some(expense) = self.total_expense {
                    row(
                        "Total cost to the participant",
                        Shown::Text(dollars(expense)),
                    );
                }
                if let Some(time) = self.average_time {
                    row("How long each time", Shown::Text(time.to_owned()));
                }
                if let Some(difficulty) = self.difficulty {
                    row("Difficulty", Shown::Text(difficulty.to_owned()));
                }
                let materials = crate::rich_text::markdown(&self.materials);
                if !materials.is_empty() {
                    row(
                        "Materials and instruments",
                        Shown::Prose {
                            html: self.materials_html.clone(),
                            markdown: materials,
                        },
                    );
                }
                if !self.special_skills.is_empty() {
                    row("Special skills", Shown::Text(self.special_skills.clone()));
                }
                if let Some(url) = &self.android_app {
                    row("Android app", Shown::Address(url.clone()));
                }
                if let Some(url) = &self.ios_app {
                    row("iOS app", Shown::Address(url.clone()));
                }
            }

            Section::LearnMore => {
                if let Some(url) = &self.url {
                    row(
                        webpage_label(Described::Project),
                        Shown::Links(vec![Link {
                            text: self.name.clone(),
                            to: Some(To::Visit(url.clone())),
                        }]),
                    );
                }
                if !self.social.is_empty() {
                    row(
                        "Social media",
                        Shown::Links(
                            self.social
                                .iter()
                                .map(|social| Link::elsewhere(social.network, &social.url))
                                .collect(),
                        ),
                    );
                }
                if let (Some((_, url)), Some(text)) = (&self.video, self.video_text()) {
                    row(
                        "How-to video",
                        Shown::Links(vec![Link::elsewhere(&text, url)]),
                    );
                }
                if let Some(url) = &self.training_materials {
                    row("Training materials", Shown::Address(url.clone()));
                }
                if let Some(url) = &self.classroom_materials {
                    row("Educator's guides", Shown::Address(url.clone()));
                }
                if !self.resources.is_empty() {
                    row(
                        "Additional resources",
                        Shown::List(
                            self.resources
                                .iter()
                                .map(|file| Link {
                                    text: file.name.clone(),
                                    to: Some(To::Download(file.url.clone())),
                                })
                                .collect(),
                        ),
                    );
                }
            }

            Section::Related => {
                for (label, links) in self.related(now).rows() {
                    row(label, Shown::List(links.to_vec()));
                }
            }

            Section::Data => {
                for (label, stored, html) in [
                    (
                        "What happens with the data",
                        &self.data_results,
                        &self.data_results_html,
                    ),
                    ("Data license", &self.data_license, &self.data_license_html),
                ] {
                    let markdown = crate::rich_text::markdown(stored);
                    if !markdown.is_empty() {
                        row(
                            label,
                            Shown::Prose {
                                html: html.clone(),
                                markdown,
                            },
                        );
                    }
                }
                if let Some(url) = &self.data_url {
                    row("Where the data is", Shown::Address(url.clone()));
                }
                if let Some((label, link)) = &self.outcomes {
                    row("Outcomes", Shown::Links(vec![Link::elsewhere(label, link)]));
                }
                if !self.references.is_empty() {
                    row(
                        "Media mentions and publications",
                        Shown::List(
                            self.references
                                .iter()
                                .map(|reference| Link {
                                    text: reference.label.clone(),
                                    to: reference.url.clone().map(To::Elsewhere),
                                })
                                .collect(),
                        ),
                    );
                }
            }

            Section::Discover => {
                if !self.topics.is_empty() {
                    row("Topics", Shown::Chips(Link::in_finder(&self.topics)));
                }
                if !self.activities.is_empty() {
                    row(
                        "Related activities",
                        Shown::Chips(Link::in_finder(&self.activities)),
                    );
                }
                if !self.tags.is_empty() {
                    row(
                        "Tags",
                        Shown::Chips(Link::tags(&self.tags, FinderLink::tag_to_projects)),
                    );
                }
            }

            Section::Record => {
                let by = |editor: &str| {
                    if editor.is_empty() {
                        String::new()
                    } else {
                        format!(" by {editor}")
                    }
                };
                if staff {
                    let record = self.record.clone().unwrap_or_default();
                    if let Some(updated) = self.updated {
                        row(
                            "Last updated (project)",
                            Shown::LastChanged(format!(
                                "{}{}",
                                long_date(updated),
                                by(&record.last_editor)
                            )),
                        );
                    }
                    if let Some(edit) = &record.internal_edit {
                        row(
                            "Last updated (internal)",
                            Shown::Text(format!("{}{}", long_date(edit.when), by(&edit.editor))),
                        );
                    }
                } else if let Some(updated) = self.updated {
                    row("Last updated", Shown::Text(long_date(updated)));
                }
                if let Some(provider) = &self.provided_by {
                    row("Provided to SciStarter by", Shown::Text(provider.clone()));
                }
            }
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;
    use crate::{
        participant_file::ParticipantFile,
        project::detail::{Linked, Reference, tests::inspector},
    };

    fn labels(rows: &[Row]) -> Vec<&'static str> {
        rows.iter().map(|row| row.label).collect()
    }

    fn headed(groups: &[Group]) -> Vec<(&'static str, Vec<&'static str>)> {
        groups
            .iter()
            .map(|group| (group.section.heading(), labels(&group.rows)))
            .collect()
    }

    fn every_row(groups: Vec<Group>) -> Vec<Row> {
        groups.into_iter().flat_map(|group| group.rows).collect()
    }

    fn now() -> jiff::Timestamp {
        "2026-11-24T12:00:00Z".parse().unwrap()
    }

    #[test]
    fn a_cost_is_in_dollars_with_cents_only_when_there_are_some() {
        check!(dollars(400.0) == "$400");
        check!(dollars(117.0) == "$117");
        check!(dollars(12.5) == "$12.50");
        check!(dollars(2700.0) == "$2,700");
        check!(dollars(1_234_567.89) == "$1,234,567.89");
        check!(dollars(0.999) == "$1");
        check!(dollars(-12.5) == "-$12.50");
    }

    #[test]
    fn rows_are_gathered_under_headings_in_the_forms_words() {
        let mut project = inspector();
        project.difficulty = Some("Medium");
        project.total_expense = Some(12.5);
        project.connected = vec![Linked {
            name: "Stream Sense".into(),
            path: "/projects/stream-sense".into(),
        }];
        project.resources = vec![ParticipantFile {
            name: "Field guide".into(),
            url: "https://media.scistarter.org/guide.pdf".into(),
        }];
        project.references = vec![Reference {
            label: "In the news".into(),
            url: None,
        }];

        let groups = project.groups(false, now());
        check!(
            headed(&groups)
                == vec![
                    (
                        "What you'll need",
                        vec![
                            "Total cost to the participant",
                            "How long each time",
                            "Difficulty",
                            "Materials and instruments",
                        ]
                    ),
                    (
                        "Learn more",
                        vec!["Project webpage", "How-to video", "Additional resources"]
                    ),
                    (
                        "Related on SciStarter",
                        vec!["Related citizen science project"]
                    ),
                    ("Data and results", vec!["Media mentions and publications"]),
                    ("Find more like this", vec!["Topics", "Tags"]),
                    ("About this listing", vec!["Last updated"]),
                ]
        );

        let rows = every_row(groups);
        let value = |label: &str| {
            rows.iter()
                .find(|row| row.label == label)
                .map(|row| row.value.clone())
        };
        check!(value("Total cost to the participant") == Some(Shown::Text("$12.50".into())));
        check!(value("Last updated") == Some(Shown::Text("September 30, 2026".into())));
        check!(
            value("Related citizen science project")
                == Some(Shown::List(vec![Link::site(
                    "Stream Sense",
                    "/projects/stream-sense"
                )]))
        );
        check!(
            value("Media mentions and publications")
                == Some(Shown::List(vec![Link {
                    text: "In the news".into(),
                    to: None,
                }]))
        );
    }

    #[test]
    fn what_becomes_of_the_data_comes_before_what_came_of_the_project() {
        let mut project = inspector();
        project.data_results = "We publish the counts each year.".into();
        project.data_results_html = "<p>We publish the counts each year.</p>".into();
        project.data_license = "CC BY 4.0".into();
        project.data_license_html = "<p>CC BY 4.0</p>".into();
        project.data_url = Some("https://osf.io/bees".into());
        project.outcomes = Some(("Counts".into(), "https://osf.io/bees/counts".into()));

        let groups = project.groups(false, now());
        let data = groups
            .iter()
            .find(|group| group.section == Section::Data)
            .unwrap();
        check!(
            labels(&data.rows)
                == [
                    "What happens with the data",
                    "Data license",
                    "Where the data is",
                    "Outcomes",
                ]
        );
        check!(
            data.rows[1].value
                == Shown::Prose {
                    html: "<p>CC BY 4.0</p>".into(),
                    markdown: "CC BY 4.0".into(),
                }
        );
    }

    #[test]
    fn tags_find_more_like_them_in_the_project_finder() {
        let mut project = inspector();
        project.tags = vec!["bees & wasps".into()];

        let rows = every_row(project.groups(false, now()));
        check!(
            rows.iter()
                .find(|row| row.label == "Tags")
                .map(|row| &row.value)
                == Some(&Shown::Chips(vec![Link::site(
                    "bees & wasps",
                    "/finder?tag=bees%20%26%20wasps"
                )]))
        );
    }

    #[test]
    fn staff_are_told_who_made_the_last_edits() {
        use crate::project::detail::{Edit, StaffRecord};

        let mut project = inspector();
        project.record = Some(StaffRecord {
            last_editor: "roland@example.org".into(),
            internal_edit: Some(Edit {
                when: "2026-10-02T15:00:00Z".parse().unwrap(),
                editor: String::new(),
            }),
        });

        let groups = project.groups(true, now());
        let record = groups.last().unwrap();
        check!(record.section == Section::Record);
        check!(
            record.rows
                == vec![
                    Row {
                        label: "Last updated (project)",
                        value: Shown::LastChanged(
                            "September 30, 2026 by roland@example.org".into()
                        ),
                    },
                    Row {
                        label: "Last updated (internal)",
                        value: Shown::Text("October 2, 2026".into()),
                    },
                ]
        );

        let groups = project.groups(false, now());
        check!(labels(&groups.last().unwrap().rows) == vec!["Last updated"]);
    }
}
