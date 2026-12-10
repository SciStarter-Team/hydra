//! The rows of details under a project's description: one list, which its
//! page and its Markdown both write, in the order the project form asks for
//! them and in the form's words, so that what a project gave reads the same
//! wherever it's shown, as orrery's `project::rows` lists them.

use super::detail::ProjectDetail;
use crate::{
    add::words::webpage_label,
    component::detail_page::{
        link::{Link, To},
        long_date,
    },
    rewrite::Described,
    search::projects::filter_path,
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

impl ProjectDetail {
    /// The rows a visitor is shown, who is `staff` or not.
    pub fn rows(&self, staff: bool) -> Vec<Row> {
        let mut rows: Vec<Row> = Vec::new();
        let mut row = |label: &'static str, value: Shown| rows.push(Row { label, value });

        // When and where; who can take part is told with where, over the
        // description.
        if !self.ways.is_empty() {
            row(
                "How people take part",
                Shown::Chips(
                    self.ways
                        .iter()
                        .map(|way| Link {
                            text: way.name.to_owned(),
                            to: way.filter.map(|filter| To::Site(filter_path(filter))),
                        })
                        .collect(),
                ),
            );
        }

        // Its links.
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

        // Taking part.
        if !self.frequency.is_empty() {
            row(
                "How often to take part",
                Shown::Text(self.frequency.clone()),
            );
        }
        if let Some(time) = self.average_time {
            row("How long each time", Shown::Text(time.to_owned()));
        }
        if let Some(difficulty) = self.difficulty {
            row("Difficulty", Shown::Text(difficulty.to_owned()));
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

        // What participants need.
        if let Some(expense) = self.total_expense {
            row(
                "Total cost to the participant",
                Shown::Text(dollars(expense)),
            );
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
        if let Some(url) = &self.android_app {
            row("Android app", Shown::Address(url.clone()));
        }
        if let Some(url) = &self.ios_app {
            row("iOS app", Shown::Address(url.clone()));
        }
        if !self.special_skills.is_empty() {
            row("Special skills", Shown::Text(self.special_skills.clone()));
        }

        // Helping people discover it.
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
            row("Tags", Shown::Chips(Link::tags(&self.tags)));
        }

        // Related projects.
        if let Some(parent) = &self.part_of {
            row(
                "Part of a larger project",
                Shown::Links(vec![Link::site(&parent.name, &parent.path)]),
            );
        }
        if !self.connected.is_empty() {
            row(
                "Connected projects",
                Shown::Links(
                    self.connected
                        .iter()
                        .map(|project| Link::site(&project.name, &project.path))
                        .collect(),
                ),
            );
        }

        // What's been said of it, and what came of it.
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
        if let Some((label, link)) = &self.outcomes {
            row("Outcomes", Shown::Links(vec![Link::elsewhere(label, link)]));
        }

        // The record.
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
        rows
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;
    use crate::{
        participant_file::ParticipantFile,
        project::detail::{Linked, Reference, Way, tests::inspector},
        search::query::Filter,
    };

    fn labels(rows: &[Row]) -> Vec<&'static str> {
        rows.iter().map(|row| row.label).collect()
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
    fn rows_come_in_the_forms_order_and_words() {
        let mut project = inspector();
        project.frequency = "Every few days".into();
        project.difficulty = Some("Medium");
        project.ways = vec![
            Way {
                name: "Virtual",
                filter: Some(Filter::Online),
            },
            Way {
                name: "Outdoors",
                filter: Some(Filter::Outdoors),
            },
        ];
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

        let rows = project.rows(false);
        check!(
            labels(&rows)
                == vec![
                    "How people take part",
                    "Project webpage",
                    "How-to video",
                    "How often to take part",
                    "How long each time",
                    "Difficulty",
                    "Additional resources",
                    "Total cost to the participant",
                    "Materials and instruments",
                    "Topics",
                    "Tags",
                    "Connected projects",
                    "Media mentions and publications",
                    "Last updated",
                ]
        );

        let value = |label: &str| {
            rows.iter()
                .find(|row| row.label == label)
                .map(|row| row.value.clone())
        };
        check!(
            value("How people take part")
                == Some(Shown::Chips(vec![
                    Link {
                        text: "Virtual".into(),
                        to: Some(To::Site("/finder?filters=1".into())),
                    },
                    Link {
                        text: "Outdoors".into(),
                        to: Some(To::Site("/finder?filters=12".into())),
                    },
                ]))
        );
        check!(value("Total cost to the participant") == Some(Shown::Text("$12.50".into())));
        check!(value("Last updated") == Some(Shown::Text("September 30, 2026".into())));
        check!(
            value("Connected projects")
                == Some(Shown::Links(vec![Link::site(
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

        let rows = project.rows(true);
        let records: Vec<&Row> = rows
            .iter()
            .filter(|row| row.label.starts_with("Last updated"))
            .collect();
        check!(
            records
                == vec![
                    &Row {
                        label: "Last updated (project)",
                        value: Shown::LastChanged(
                            "September 30, 2026 by roland@example.org".into()
                        ),
                    },
                    &Row {
                        label: "Last updated (internal)",
                        value: Shown::Text("October 2, 2026".into()),
                    },
                ]
        );

        let rows = project.rows(false);
        check!(
            rows.iter()
                .filter(|row| row.label.starts_with("Last updated"))
                .map(|row| row.label)
                .collect::<Vec<_>>()
                == vec!["Last updated"]
        );
    }
}
