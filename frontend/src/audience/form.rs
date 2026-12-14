//! The question of who a project or an event is for, as both forms ask it
//! (orrery's `detail::form::audience`; [`super`] has what's saved): open to
//! everyone or for specific audiences, and which ones, and who they are in
//! the organizer's words; and the ages it suits, as all ages, a minimum age,
//! or, for a project ([`ages_one_by_one_offered`]), age groups chosen one by
//! one. Who and the ages are asked only for specific audiences (Daniel, Dec
//! 2026): open to everyone, it's for all ages.
//!
//! Every answer is saved as it's given ([`AudienceAnswers::saves`]): "All
//! ages" and the minimum ages save the age bands they stand for, so the
//! finders' age filters find them as they find any band, and the form tells
//! them back from the bands ([`AgeBands::reach`]). Specific audiences chosen
//! for one then made open to everyone are dropped, and so is what was said
//! about them.
//!
//! An event isn't asked its ages ([`ages_asked`]): open to everyone, it
//! saves all of them, as one asked would, and for specific audiences it
//! keeps those it was saved with.

use std::collections::BTreeSet;

use anyhow::Error;
use sailfish::TemplateOnce;

use super::{
    AgeBands, AudienceGroups, AudienceKind, DETAILS_HINT, DETAILS_LABEL, DETAILS_LIMIT,
    OTHER_MISSING, Reach, SavedAudience, ages_asked, ages_legend, ages_missing, audience_missing,
    audience_undescribed, details_help,
};
use crate::{
    choice::{ChoiceList, ChoiceLists},
    component::floating_field::{FieldKind, FieldProblems, FloatingField, FormErrors},
    rewrite::Described,
};

/// Whether the question offers the audiences ([`ChoiceList::AudienceGroup`])
/// to choose for one for specific audiences, as orrery's `OFFER_GROUPS`. It
/// doesn't (Daniel and Darlene, Dec 2026: no structured audience categories
/// for now), so specific audiences are described in the organizer's words.
/// The list, and what was saved from it, are kept as they are for when it's
/// offered again.
pub const OFFER_GROUPS: bool = false;

/// Whether `of`'s form offers the age groups to choose one by one, besides
/// all ages and a minimum age (orrery's function of the same name): a
/// project's does; an event's asks only all ages or a minimum age (Daniel,
/// Dec 2026, from Darlene's Event Finder simplification).
pub fn ages_one_by_one_offered(of: Described) -> bool {
    match of {
        Described::Event => false,
        Described::Project => true,
    }
}

/// The answers to "What ages?" that `of`'s form offers, its answers saved
/// as `saved`. One not offered the age groups one by one still is when
/// that's how it was saved, so they aren't lost.
pub fn reaches_offered(of: Described, saved: Option<&AudienceAnswers>) -> Vec<Reach> {
    Reach::offered()
        .into_iter()
        .filter(|reach| {
            *reach != Reach::Chosen
                || ages_one_by_one_offered(of)
                || saved.is_some_and(|saved| saved.reach == Reach::Chosen)
        })
        .collect()
}

/// The form's name for the answer to whether it's for specific audiences.
pub const SPECIFIC_FIELD: &str = "limited";

/// The form's name for the audiences chosen, submitted as `audience_groups[]`.
pub const GROUPS_FIELD: &str = "audience_groups";

/// The form's name for the answer to "What ages?".
pub const REACH_FIELD: &str = "ages";

/// The form's name for the age groups chosen one by one, submitted as
/// `audience[]`, which their problems are told under.
pub const AGES_FIELD: &str = "audience";

/// The form's name for more about who it's for, which problems with the
/// audiences are told under.
pub const DETAILS_FIELD: &str = "limited_to";

/// The value [`SPECIFIC_FIELD`] has for specific audiences.
const SPECIFIC: &str = "limited";

/// The lists the question picks from, and whether it offers the audiences
/// ([`OFFER_GROUPS`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudienceChoices {
    pub bands: AgeBands,
    pub groups: AudienceGroups,
    pub offer_groups: bool,
}

impl AudienceChoices {
    pub async fn load() -> Result<AudienceChoices, Error> {
        Ok(AudienceChoices {
            bands: AgeBands::load().await?,
            groups: AudienceGroups::load().await?,
            offer_groups: OFFER_GROUPS,
        })
    }

    /// As `lists`, every list loaded, holds them.
    pub fn of(lists: &ChoiceLists) -> AudienceChoices {
        AudienceChoices {
            bands: AgeBands::of(lists.get(ChoiceList::Audience)),
            groups: AudienceGroups::new(lists.get(ChoiceList::AudienceGroup).to_vec()),
            offer_groups: OFFER_GROUPS,
        }
    }
}

/// The answers, as the form holds them; by default, a new one's: open to
/// everyone, all ages.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudienceAnswers {
    /// For specific audiences, rather than open to everyone.
    pub specific: bool,

    /// The audiences chosen, kept while it's open to everyone so that
    /// choosing specific audiences again brings them back; saved only for
    /// one for specific audiences.
    pub groups: Vec<String>,

    /// The answer to "What ages?".
    pub reach: Reach,

    /// The age groups chosen one by one, which [`Reach::Chosen`] saves.
    pub ages: Vec<String>,

    /// More about who it's for (`limited_to`), as typed.
    pub details: String,
}

impl AudienceAnswers {
    /// As `audience`, one of `of`'s, was saved. Who and the ages are asked
    /// only for specific audiences, so one saved open to everyone but with
    /// more about who it's for, or, where its ages are asked
    /// ([`ages_asked`]), for fewer than all ages, is told back as for
    /// specific audiences, rather than have an edit drop or widen them
    /// unseen; one saved open to everyone otherwise is for all ages. One
    /// saved for specific audiences without ages is asked them one by one,
    /// none chosen.
    pub fn saved(of: Described, audience: &SavedAudience, bands: &AgeBands) -> AudienceAnswers {
        let mut reach = bands.reach(&audience.ages);
        let mut specific = audience.specific || !audience.details.trim().is_empty();
        if !specific {
            if audience.ages.is_empty() || !ages_asked(of) {
                reach = Reach::All;
            } else if reach != Reach::All {
                specific = true;
            }
        }
        AudienceAnswers {
            specific,
            groups: audience.groups.iter().cloned().collect(),
            reach,
            ages: bands.arrange(&audience.ages),
            details: audience.details.clone(),
        }
    }

    /// As submitted: `limited` ("limited" for specific audiences),
    /// `audience_groups[]`, `ages` ([`Reach::key`]), `audience[]` (the age
    /// groups chosen one by one) and `limited_to`. An answer to "What ages?"
    /// that isn't one offered asks the age groups one by one. One open to
    /// everyone is for all ages, whatever the hidden question says.
    pub fn submitted(
        limited: &str,
        groups: Vec<String>,
        ages: &str,
        chosen: Vec<String>,
        details: String,
    ) -> AudienceAnswers {
        let specific = limited.trim() == SPECIFIC;
        let reach = if specific {
            Reach::from_key(ages).unwrap_or(Reach::Chosen)
        } else {
            Reach::All
        };
        AudienceAnswers {
            specific,
            groups,
            reach,
            ages: chosen,
            details,
        }
    }

    /// The slugs of the age bands it saves, youngest first.
    pub fn bands(&self, bands: &AgeBands) -> Vec<String> {
        bands.of_reach(self.reach, &self.ages)
    }

    /// The audiences it saves: none for one open to everyone.
    pub fn groups_saved(&self) -> &[String] {
        if self.specific { &self.groups } else { &[] }
    }

    /// What one of `of`'s saves, with `choices` the lists it picks from and
    /// `kept` what it was saved with (nothing, for a new one): only bands,
    /// only audiences offered to it ([`AudienceGroups::offered`]), and more
    /// about who it's for only for specific audiences. While the audiences
    /// aren't offered ([`AudienceChoices::offer_groups`]), it keeps those it
    /// was saved with, unless it's now open to everyone; so it does the
    /// ages, while they aren't asked ([`ages_asked`]), unless it's now open
    /// to everyone, which is for all of them.
    pub fn saves(
        &self,
        of: Described,
        choices: &AudienceChoices,
        kept: &SavedAudience,
    ) -> SavedAudience {
        let groups = if !choices.offer_groups {
            if self.specific {
                kept.groups.clone()
            } else {
                BTreeSet::new()
            }
        } else {
            self.groups_saved()
                .iter()
                .filter(|slug| {
                    choices
                        .groups
                        .get(slug)
                        .is_some_and(|group| group.offered_to(&kept.groups))
                })
                .cloned()
                .collect()
        };
        let ages = if ages_asked(of) || !self.specific {
            self.bands(&choices.bands)
                .into_iter()
                .filter(|slug| choices.bands.get(slug).is_some())
                .collect()
        } else {
            kept.ages.clone()
        };
        SavedAudience {
            specific: self.specific,
            groups,
            ages,
            details: if self.specific {
                self.details.trim().to_string()
            } else {
                String::new()
            },
        }
    }

    /// What's wrong with the answers for `of`, as `errors` tells it: no age
    /// groups chosen one by one (unless it was saved without ages, and
    /// still is), where they're asked ([`ages_asked`]); specific audiences
    /// at all ages not described (while the audiences aren't offered,
    /// [`AudienceChoices::offer_groups`], ages asked and narrowed say who
    /// it's for), or neither chosen nor described, or "Other" not
    /// described; or more about who it's for than [`DETAILS_LIMIT`], which
    /// is asked only for specific audiences.
    pub fn check(
        &self,
        errors: &mut FormErrors,
        of: Described,
        choices: &AudienceChoices,
        saved: Option<&AudienceAnswers>,
    ) {
        let saved_without_ages = saved.is_some_and(|saved| saved.bands(&choices.bands).is_empty());
        let asked = ages_asked(of);
        if asked && self.bands(&choices.bands).is_empty() && !saved_without_ages {
            errors.require(AGES_FIELD, ages_missing(of));
        }

        // More about who it's for is only for specific audiences: for one
        // open to everyone, what the hidden field holds isn't saved, so it
        // isn't checked.
        if !self.specific {
            return;
        }
        let details = self.details.trim();
        if details.chars().count() > DETAILS_LIMIT {
            errors.refuse(
                DETAILS_FIELD,
                &format!("Shorten this to {DETAILS_LIMIT} characters or fewer."),
            );
        } else if details.is_empty() {
            let groups = self.groups_saved();
            let ages = self.bands(&choices.bands);
            let narrowed = asked && !ages.is_empty() && ages != choices.bands.all();
            if !choices.offer_groups {
                if !narrowed {
                    errors.require(DETAILS_FIELD, audience_undescribed(of));
                }
            } else if choices.groups.other_among(groups) {
                errors.require(DETAILS_FIELD, OTHER_MISSING);
            } else if choices.groups.among(groups).is_empty() {
                errors.require(DETAILS_FIELD, audience_missing(of));
            }
        }
    }
}

/// One answer the question offers to choose, ticked or not.
pub struct Offered<'a> {
    pub slug: &'a str,
    pub name: &'a str,
    pub checked: bool,

    /// For an age group, the age it starts at.
    pub from: i64,
}

/// The question, in the "Who can participate?" section of either form.
#[derive(TemplateOnce)]
#[template(path = "site/audience_question.stpl.html")]
pub struct AudienceQuestion<'a> {
    specific: bool,

    /// Whether the ages are asked ([`ages_asked`]).
    ages_asked: bool,

    /// The help under more about who it's for ([`details_help`]).
    details_help: &'static str,

    /// The audiences offered, under the kinds they are.
    groups: Vec<(&'static str, Vec<Offered<'a>>)>,

    ages_legend: &'static str,

    /// The answers to "What ages?" offered, and the one given.
    reaches: Vec<Reach>,
    reach: Reach,
    bands: Vec<Offered<'a>>,

    /// The id of the message telling the age groups' problem, when they
    /// have one, and the problems told under them.
    ages_problem: Option<String>,
    ages_told: FieldProblems,

    details: FloatingField,
}

impl<'a> AudienceQuestion<'a> {
    /// The question on `of`'s form, answered as `answers`, with what it was
    /// saved with `saved`; its problems as `errors` tells them.
    pub fn of(
        of: Described,
        answers: &'a AudienceAnswers,
        saved: Option<&AudienceAnswers>,
        choices: &'a AudienceChoices,
        errors: &FormErrors,
    ) -> AudienceQuestion<'a> {
        let kept: BTreeSet<String> = saved
            .map(|saved| saved.groups.iter().cloned().collect())
            .unwrap_or_default();
        let offered: &[AudienceKind] = if choices.offer_groups {
            &AudienceKind::ALL
        } else {
            &[]
        };
        let groups = offered
            .iter()
            .map(|kind| {
                (
                    kind.label(),
                    choices
                        .groups
                        .offered(*kind, &kept)
                        .into_iter()
                        .map(|group| Offered {
                            slug: &group.slug,
                            name: &group.name,
                            checked: answers.groups.contains(&group.slug),
                            from: 0,
                        })
                        .collect::<Vec<_>>(),
                )
            })
            .filter(|(_, offered)| !offered.is_empty())
            .collect();

        let chosen = answers.bands(&choices.bands);
        let bands = choices
            .bands
            .iter()
            .map(|band| Offered {
                slug: &band.slug,
                name: &band.name,
                checked: match answers.reach {
                    Reach::Chosen => answers.ages.contains(&band.slug),
                    _ => chosen.contains(&band.slug),
                },
                from: band.from,
            })
            .collect();

        AudienceQuestion {
            specific: answers.specific,
            ages_asked: ages_asked(of),
            details_help: details_help(of),
            groups,
            ages_legend: ages_legend(of),
            reaches: reaches_offered(of, saved),
            reach: answers.reach,
            bands,
            ages_problem: errors.described_by(AGES_FIELD),
            ages_told: FieldProblems::under(errors, AGES_FIELD),
            details: FloatingField::new(
                FieldKind::Text,
                DETAILS_FIELD,
                DETAILS_LABEL,
                answers.details.as_str(),
            )
            .id("limited-to")
            .hint(DETAILS_HINT)
            .described_by("limited-to-help")
            .limit(DETAILS_LIMIT)
            .errors(errors),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audience::tests::{bands, groups, slugs};
    use assert2::check;

    /// The lists, the audiences offered, as they are once
    /// [`OFFER_GROUPS`] is on again.
    fn choices() -> AudienceChoices {
        AudienceChoices {
            bands: bands(),
            groups: groups(),
            offer_groups: true,
        }
    }

    /// The lists, the audiences not offered, as [`OFFER_GROUPS`] has them
    /// now.
    fn dormant() -> AudienceChoices {
        AudienceChoices {
            offer_groups: false,
            ..choices()
        }
    }

    /// The problems with `answers`, by field, for a project, whose ages are
    /// asked.
    fn problems(
        answers: &AudienceAnswers,
        saved: Option<&AudienceAnswers>,
    ) -> Vec<(String, String)> {
        problems_of(Described::Project, answers, saved)
    }

    fn problems_of(
        of: Described,
        answers: &AudienceAnswers,
        saved: Option<&AudienceAnswers>,
    ) -> Vec<(String, String)> {
        let mut errors = FormErrors::new();
        answers.check(&mut errors, of, &choices(), saved);
        errors
            .iter()
            .map(|error| {
                let field = error.controls().next().unwrap_or_default().to_string();
                (field, error.message.to_string())
            })
            .collect()
    }

    /// What a new project's `answers` save.
    fn saves(answers: &AudienceAnswers) -> SavedAudience {
        answers.saves(Described::Project, &choices(), &SavedAudience::default())
    }

    /// What it saves, saved with `groups`.
    fn kept(groups: BTreeSet<String>) -> SavedAudience {
        SavedAudience {
            groups,
            ..SavedAudience::default()
        }
    }

    fn set(slugs: &[&str]) -> BTreeSet<String> {
        slugs.iter().map(|slug| slug.to_string()).collect()
    }

    #[test]
    fn a_new_one_is_open_to_everyone_at_every_age() {
        let answers = AudienceAnswers::default();
        check!(problems(&answers, None).is_empty());
        let saved = saves(&answers);
        check!(!saved.specific);
        check!(saved.ages == bands().all().into_iter().collect());
        check!(saved.groups.is_empty());
    }

    #[test]
    fn a_minimum_age_saves_the_bands_from_it() {
        let answers =
            AudienceAnswers::submitted("limited", vec![], "13", slugs(&["ages-6-9"]), "".into());
        check!(saves(&answers).ages == bands().from(13).into_iter().collect());
    }

    #[test]
    fn age_groups_chosen_one_by_one_need_one() {
        let answers =
            AudienceAnswers::submitted("limited", vec![], "chosen", vec![], "Teachers".into());
        check!(
            problems(&answers, None)
                == vec![(AGES_FIELD.into(), ages_missing(Described::Project).into())]
        );

        let saved_without = AudienceAnswers {
            specific: true,
            reach: Reach::Chosen,
            ..AudienceAnswers::default()
        };
        check!(problems(&answers, Some(&saved_without)).is_empty());

        let chosen = AudienceAnswers::submitted(
            "limited",
            vec![],
            "chosen",
            slugs(&["ages-65", "ages-6-9", "adults"]),
            "".into(),
        );
        // Only bands are saved.
        check!(saves(&chosen).ages == set(&["ages-6-9", "ages-65"]));
    }

    #[test]
    fn specific_audiences_are_chosen_or_described() {
        let nothing = AudienceAnswers::submitted("limited", vec![], "all", vec![], "".into());
        check!(
            problems(&nothing, None)
                == vec![(
                    DETAILS_FIELD.into(),
                    audience_missing(Described::Project).into()
                )]
        );

        let other =
            AudienceAnswers::submitted("limited", slugs(&["other"]), "all", vec![], " ".into());
        check!(problems(&other, None) == vec![(DETAILS_FIELD.into(), OTHER_MISSING.into())]);

        let scouts =
            AudienceAnswers::submitted("limited", slugs(&["girl-scouts"]), "13", vec![], "".into());
        check!(problems(&scouts, None).is_empty());
        check!(saves(&scouts).groups == set(&["girl-scouts"]));

        let described = AudienceAnswers::submitted(
            "limited",
            vec![],
            "18",
            vec![],
            "Library cardholders".into(),
        );
        check!(problems(&described, None).is_empty());
    }

    #[test]
    fn while_the_audiences_arent_offered_specific_ones_are_described() {
        let choices = dormant();
        let problems = |answers: &AudienceAnswers| {
            let mut errors = FormErrors::new();
            answers.check(&mut errors, Described::Project, &choices, None);
            errors
                .iter()
                .map(|error| error.message.to_string())
                .collect::<Vec<_>>()
        };
        let undescribed = vec![audience_undescribed(Described::Project).to_string()];

        let nothing = AudienceAnswers::submitted("limited", vec![], "all", vec![], " ".into());
        check!(problems(&nothing) == undescribed);
        // One sent anyway doesn't describe them.
        let scouts = AudienceAnswers::submitted(
            "limited",
            slugs(&["girl-scouts"]),
            "all",
            vec![],
            "".into(),
        );
        check!(problems(&scouts) == undescribed);
        let described = AudienceAnswers::submitted(
            "limited",
            vec![],
            "all",
            vec![],
            "Library cardholders".into(),
        );
        check!(problems(&described).is_empty());
        // Ages narrowed say who it's for.
        let teens = AudienceAnswers::submitted("limited", vec![], "13", vec![], "".into());
        check!(problems(&teens).is_empty());
        check!(
            teens
                .saves(Described::Project, &choices, &SavedAudience::default())
                .details
                .is_empty()
        );
        let everyone = AudienceAnswers::submitted("everyone", vec![], "all", vec![], "".into());
        check!(problems(&everyone).is_empty());
    }

    #[test]
    fn while_the_audiences_arent_offered_those_saved_are_kept() {
        let choices = dormant();
        let saved = set(&["girl-scouts"]);
        let specific = AudienceAnswers::submitted(
            "limited",
            slugs(&["osher"]),
            "all",
            vec![],
            "Scouts".into(),
        );
        check!(
            specific
                .saves(Described::Project, &choices, &kept(saved.clone()))
                .groups
                == saved
        );
        let everyone = AudienceAnswers::submitted("everyone", vec![], "all", vec![], "".into());
        check!(
            everyone
                .saves(Described::Project, &choices, &kept(saved.clone()))
                .groups
                .is_empty()
        );

        let html = AudienceQuestion::of(
            Described::Event,
            &specific,
            None,
            &choices,
            &FormErrors::new(),
        )
        .render_once()
        .unwrap();
        check!(!html.contains(crate::audience::GROUPS_LEGEND));
        check!(!html.contains(GROUPS_FIELD));
        check!(
            html.contains(r#"<p id="limited-to-help" class="field-help">Say who can take part."#)
        );
    }

    #[test]
    fn audiences_and_details_are_dropped_for_one_open_to_everyone() {
        let answers = AudienceAnswers::submitted(
            "everyone",
            slugs(&["girl-scouts"]),
            "all",
            vec![],
            " Children must come with an adult ".into(),
        );
        check!(problems(&answers, None).is_empty());
        let saved = saves(&answers);
        check!(saved.groups.is_empty());
        check!(saved.details.is_empty());
    }

    #[test]
    fn only_audiences_offered_are_saved() {
        let mut choices = choices();
        for group in &mut choices.groups.0 {
            if group.slug == "osher" {
                group.deprecated = Some(common::timestring::TimeString::now());
            }
        }
        let answers = AudienceAnswers::submitted(
            "limited",
            slugs(&["osher", "nonsense"]),
            "all",
            vec![],
            "".into(),
        );
        check!(
            answers
                .saves(Described::Project, &choices, &SavedAudience::default())
                .groups
                .is_empty()
        );
        check!(
            answers
                .saves(Described::Project, &choices, &kept(set(&["osher"])))
                .groups
                == set(&["osher"])
        );
    }

    #[test]
    fn details_are_held_to_the_limit_only_for_specific_audiences() {
        let over = "x".repeat(DETAILS_LIMIT + 1);
        let specific = AudienceAnswers::submitted("limited", vec![], "all", vec![], over.clone());
        check!(problems(&specific, None).len() == 1);
        // Open to everyone, what the hidden field holds isn't saved.
        let everyone = AudienceAnswers::submitted("everyone", vec![], "all", vec![], over);
        check!(problems(&everyone, None).is_empty());
    }

    /// Saved open to everyone with more about who it's for (from orrery's
    /// older forms or the API), it's told back as specific, so that an edit
    /// doesn't drop what was said; an event's ages follow.
    #[test]
    fn details_saved_for_one_open_to_everyone_are_told_back_as_specific() {
        let noted = SavedAudience {
            specific: false,
            ages: bands().from(18).into_iter().collect(),
            details: "Teachers".into(),
            ..SavedAudience::default()
        };
        let answers = AudienceAnswers::saved(Described::Project, &noted, &bands());
        check!(answers.specific);
        check!(answers.reach == Reach::From(18));
        check!(answers.details == "Teachers");
        // Blank details say nothing.
        let blank = SavedAudience {
            details: "  ".into(),
            ages: bands().all().into_iter().collect(),
            ..noted
        };
        check!(!AudienceAnswers::saved(Described::Project, &blank, &bands()).specific);
    }

    #[test]
    fn what_was_saved_is_told_back_as_it_was_asked() {
        let audience = SavedAudience {
            specific: true,
            groups: set(&["girl-scouts"]),
            ages: set(&[
                "ages-65",
                "ages-13-17",
                "ages-18-24",
                "ages-25-34",
                "ages-35-64",
            ]),
            details: "Current members only.".into(),
        };
        let answers = AudienceAnswers::saved(Described::Project, &audience, &bands());
        check!(answers.reach == Reach::From(13));
        check!(answers.groups == slugs(&["girl-scouts"]));
        check!(answers.bands(&bands()) == bands().from(13));
    }

    #[test]
    fn the_question_offers_each_kind_of_audience_under_its_heading() {
        let choices = choices();
        let answers =
            AudienceAnswers::submitted("limited", slugs(&["girl-scouts"]), "18", vec![], "".into());
        let html = AudienceQuestion::of(
            Described::Project,
            &answers,
            None,
            &choices,
            &FormErrors::new(),
        )
        .render_once()
        .unwrap();
        check!(html.contains("Professional audiences"));
        check!(html.contains("SciStarter communities"));
        check!(html.contains(r#"value="girl-scouts" checked"#));
        check!(html.contains(r#"<option value="18" selected>Ages 18 and older</option>"#));
        check!(html.contains(r#"value="ages-18-24" data-from="18" checked"#));
        check!(!html.contains(r#"value="ages-13-17" data-from="13" checked"#));
        check!(html.contains("What ages is this project suitable for?"));
        check!(html.contains(r#"name="limited" value="limited" checked"#));
    }

    #[test]
    fn one_open_to_everyone_is_for_all_ages_whatever_the_hidden_question_says() {
        let answers = AudienceAnswers::submitted("everyone", vec![], "18", vec![], "".into());
        check!(answers.reach == Reach::All);
        check!(saves(&answers).ages == bands().all().into_iter().collect());

        let specific =
            AudienceAnswers::submitted("limited", vec![], "18", vec![], "Teachers".into());
        check!(saves(&specific).ages == bands().from(18).into_iter().collect());
    }

    #[test]
    fn one_saved_open_to_everyone_for_fewer_ages_is_told_back_as_specific() {
        let adults = SavedAudience {
            specific: false,
            ages: bands().from(18).into_iter().collect(),
            ..SavedAudience::default()
        };
        let answers = AudienceAnswers::saved(Described::Project, &adults, &bands());
        check!(answers.specific);
        check!(answers.reach == Reach::From(18));

        let unsaid = SavedAudience {
            ages: BTreeSet::new(),
            ..adults
        };
        let answers = AudienceAnswers::saved(Described::Project, &unsaid, &bands());
        check!(!answers.specific);
        check!(answers.reach == Reach::All);
    }

    #[test]
    fn an_event_is_offered_age_groups_one_by_one_only_when_it_was_saved_so() {
        check!(
            reaches_offered(Described::Event, None)
                == vec![Reach::All, Reach::From(13), Reach::From(18)]
        );
        let chosen = AudienceAnswers {
            specific: true,
            reach: Reach::Chosen,
            ages: slugs(&["ages-6-9"]),
            ..AudienceAnswers::default()
        };
        check!(reaches_offered(Described::Event, Some(&chosen)).contains(&Reach::Chosen));
        check!(reaches_offered(Described::Project, None) == Reach::offered());
    }

    #[test]
    fn the_ages_are_asked_only_for_specific_audiences() {
        let choices = choices();
        let answers = AudienceAnswers::default();
        let question = |of| {
            AudienceQuestion::of(of, &answers, None, &choices, &FormErrors::new())
                .render_once()
                .unwrap()
        };
        // An event's aren't asked at all.
        let event = question(Described::Event);
        check!(!event.contains("audience-ages"));
        check!(!event.contains(r#"name="ages""#));
        check!(!event.contains(r#"name="audience[]""#));
        check!(event.contains(r#"<div class="field-group" data-when="limited">"#));
        let project = question(Described::Project);
        check!(project.contains(r#"<div class="field-group audience-ages" data-when="limited">"#));
        check!(project.contains(r#"<option value="chosen""#));
    }

    #[test]
    fn an_events_ages_are_neither_asked_nor_saved_unless_its_open_to_everyone() {
        let saved = SavedAudience {
            specific: true,
            ages: bands().from(18).into_iter().collect(),
            details: "Teachers".into(),
            ..SavedAudience::default()
        };

        // For a specific audience, it's asked no ages, and those it has are
        // kept as they are.
        let teachers = AudienceAnswers::submitted("limited", vec![], "", vec![], "Teachers".into());
        check!(problems_of(Described::Event, &teachers, None).is_empty());
        check!(teachers.saves(Described::Event, &choices(), &saved).ages == saved.ages);
        check!(
            teachers
                .saves(Described::Event, &choices(), &SavedAudience::default())
                .ages
                .is_empty()
        );

        // Its ages don't say who it's for, since they aren't asked.
        let nobody = AudienceAnswers::submitted("limited", vec![], "", vec![], "".into());
        let mut errors = FormErrors::new();
        nobody.check(&mut errors, Described::Event, &dormant(), None);
        check!(
            errors
                .iter()
                .map(|error| error.message.to_string())
                .collect::<Vec<_>>()
                == vec![audience_undescribed(Described::Event).to_string()]
        );

        // Open to everyone, it's for every age.
        let everyone = AudienceAnswers::submitted("everyone", vec![], "", vec![], "".into());
        check!(
            everyone.saves(Described::Event, &choices(), &saved).ages
                == bands().all().into_iter().collect()
        );
    }

    #[test]
    fn an_event_saved_open_to_everyone_for_fewer_ages_is_still_open_to_everyone() {
        let adults = SavedAudience {
            specific: false,
            ages: bands().from(18).into_iter().collect(),
            ..SavedAudience::default()
        };
        let answers = AudienceAnswers::saved(Described::Event, &adults, &bands());
        check!(!answers.specific);
        check!(answers.reach == Reach::All);
    }
}
