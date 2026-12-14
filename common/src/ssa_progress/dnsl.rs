//! Do NASA Science LIVE (DNSL): which Solar System Ambassadors registered
//! for its webinars and which attended, as of any day.
//!
//! DNSL runs as webinars on SciStarter's Zoom account, and staff import that
//! account's webinars into the site's database. The caller reads its copy
//! and hands every webinar in, as [`Webinar`]s, to [`Dnsl::new`], which keeps
//! those whose topic names DNSL ([`is_dnsl`]).
//!
//! **A DNSL is a day.** Several webinars can take registrations for the same
//! DNSL (a month's "Save the Date" webinar beside the recurring one), and
//! one day can have two sessions, an afternoon and an evening one. They are
//! all the same DNSL, so each is counted by its day in the webinar's time
//! zone, which the caller works out.
//!
//! **Registered** means a registration made by the day asked about for an
//! occurrence on the DNSL's day. A registration that names no occurrence is
//! for all of its webinar's occurrences; one for a webinar with no schedule
//! counts towards each person's total but belongs to no day.
//!
//! **Attended** means joining a session held on the DNSL's day, by the day
//! asked about. Rehearsals on other days are left out: a session counts
//! only on one of its webinar's scheduled days, or, for a webinar with no
//! schedule, when someone who registered joined it. An attendee is taken to
//! be the address they registered under, when Zoom ties them to a
//! registration, and otherwise the address they joined with.
//!
//! Who among those addresses is an SSA is for the caller to say, in
//! [`Dnsl::as_of`]; the report matches each to the roster addresses whose
//! person it belongs to.
//!
//! **Shared file.** Byte-identical in orrery
//! (`src/staff/ssa_progress/dnsl.rs`) and hydra
//! (`common/src/ssa_progress/dnsl.rs`); see `report.rs`.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::super::report_kit::day::Day;

/// Whether a webinar's topic names it as a DNSL.
pub fn is_dnsl(topic: &str) -> bool {
    topic.to_lowercase().contains("do nasa science live")
}

/// A webinar, as the site's copy of the Zoom account holds it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Webinar {
    pub topic: String,
    pub occurrences: Vec<Occurrence>,
    pub registrants: Vec<Registrant>,
    pub sessions: Vec<Session>,
}

/// One scheduled time of a webinar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Occurrence {
    /// Zoom's id for it, which registrations name.
    pub id: String,
    /// The day it starts, in the webinar's time zone.
    pub day: Day,
}

/// Someone registered for a webinar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registrant {
    /// Zoom's id for the registration, which attendance names.
    pub id: String,
    pub email: String,
    /// The day (UTC) they registered.
    pub registered: Day,
    /// The [`Occurrence::id`]s they registered for; none means all of them.
    pub occurrences: Vec<String>,
}

/// A time a webinar was held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    /// The day it started, in the webinar's time zone.
    pub day: Day,
    pub attendees: Vec<Attendee>,
}

/// Someone who joined a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attendee {
    /// The [`Registrant::id`] Zoom ties them to; blank when it ties them to
    /// none.
    pub registrant: String,
    /// The address they joined with, which may be blank.
    pub email: String,
    /// The day (UTC) they joined.
    pub joined: Day,
}

/// What a registration or an attendance is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Slot {
    /// The DNSL on this day.
    Day(Day),
    /// A webinar with no schedule, by its place among the webinars given.
    Unscheduled(usize),
}

/// One address registering for, or attending, one DNSL.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mark {
    /// In the form the report compares.
    address: String,
    /// The day (UTC) it happened.
    on: Day,
    slot: Slot,
}

/// Every DNSL registration and attendance.
#[derive(Debug, Default)]
pub struct Dnsl {
    registrations: Vec<Mark>,
    attendances: Vec<Mark>,
}

impl Dnsl {
    /// The DNSL registrations and attendance among `webinars`, which may be
    /// all of the account's webinars.
    pub fn new(webinars: impl IntoIterator<Item = Webinar>) -> Dnsl {
        let mut dnsl = Dnsl::default();

        for (index, webinar) in webinars
            .into_iter()
            .enumerate()
            .filter(|(_, webinar)| is_dnsl(&webinar.topic))
        {
            let days: HashMap<&str, Day> = webinar
                .occurrences
                .iter()
                .map(|occurrence| (occurrence.id.as_str(), occurrence.day))
                .collect();
            let every_day: BTreeSet<Slot> = if days.is_empty() {
                BTreeSet::from([Slot::Unscheduled(index)])
            } else {
                days.values().map(|day| Slot::Day(*day)).collect()
            };

            for registrant in &webinar.registrants {
                let slots: BTreeSet<Slot> = if registrant.occurrences.is_empty() {
                    every_day.clone()
                } else {
                    registrant
                        .occurrences
                        .iter()
                        .filter_map(|id| days.get(id.as_str()))
                        .map(|day| Slot::Day(*day))
                        .collect()
                };

                for slot in slots {
                    dnsl.registrations.push(Mark {
                        address: normalize(&registrant.email),
                        on: registrant.registered,
                        slot,
                    });
                }
            }

            let registered: HashMap<&str, &str> = webinar
                .registrants
                .iter()
                .map(|registrant| (registrant.id.as_str(), registrant.email.as_str()))
                .collect();

            for session in &webinar.sessions {
                let held = if days.is_empty() {
                    session
                        .attendees
                        .iter()
                        .any(|attendee| !attendee.registrant.is_empty())
                } else {
                    every_day.contains(&Slot::Day(session.day))
                };

                if !held {
                    continue;
                }

                for attendee in &session.attendees {
                    let address = registered
                        .get(attendee.registrant.as_str())
                        .copied()
                        .unwrap_or(&attendee.email);

                    dnsl.attendances.push(Mark {
                        address: normalize(address),
                        on: attendee.joined,
                        slot: Slot::Day(session.day),
                    });
                }
            }
        }

        dnsl.registrations.retain(|mark| !mark.address.is_empty());
        dnsl.attendances.retain(|mark| !mark.address.is_empty());
        dnsl
    }

    /// Who had registered for and attended each DNSL by the end of `day`,
    /// counting only SSAs. `people` gives the roster addresses an address
    /// belongs to, none for someone who is not an SSA.
    pub fn as_of(&self, day: Day, people: impl Fn(&str) -> BTreeSet<String>) -> DnslProgress {
        #[derive(Default)]
        struct Tally {
            registered: BTreeSet<String>,
            attended: BTreeSet<String>,
            any_attended: bool,
        }

        #[derive(Default)]
        struct Slots {
            registered: BTreeSet<Slot>,
            attended: BTreeSet<Slot>,
        }

        let mut days: BTreeMap<Day, Tally> = BTreeMap::new();
        let mut persons: BTreeMap<String, Slots> = BTreeMap::new();

        for mark in self.registrations.iter().filter(|mark| mark.on <= day) {
            let tally = match mark.slot {
                Slot::Day(dnsl) => Some(days.entry(dnsl).or_default()),
                Slot::Unscheduled(_) => None,
            };
            let addresses = people(&mark.address);

            for address in &addresses {
                persons
                    .entry(address.clone())
                    .or_default()
                    .registered
                    .insert(mark.slot);
            }

            if let Some(tally) = tally {
                tally.registered.extend(addresses);
            }
        }

        for mark in self.attendances.iter().filter(|mark| mark.on <= day) {
            let Slot::Day(dnsl) = mark.slot else {
                continue;
            };
            let tally = days.entry(dnsl).or_default();
            tally.any_attended = true;

            for address in people(&mark.address) {
                persons
                    .entry(address.clone())
                    .or_default()
                    .attended
                    .insert(mark.slot);
                tally.attended.insert(address);
            }
        }

        let mut people: Vec<DnslPerson> = persons
            .into_iter()
            .map(|(address, slots)| DnslPerson {
                address,
                registered: slots.registered.len(),
                attended: slots.attended.len(),
            })
            .collect();
        people.sort_by(|a, b| {
            b.attended
                .cmp(&a.attended)
                .then(b.registered.cmp(&a.registered))
                .then(a.address.cmp(&b.address))
        });

        DnslProgress {
            days: days
                .into_iter()
                .map(|(dnsl, tally)| DnslDay {
                    day: dnsl,
                    registered: tally.registered.len(),
                    attended: (dnsl <= day || tally.any_attended).then_some(tally.attended.len()),
                })
                .collect(),
            people,
        }
    }
}

/// An address as the report compares it.
fn normalize(address: &str) -> String {
    address.trim().to_lowercase()
}

/// The SSAs' DNSL registrations and attendance as of one day.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DnslProgress {
    /// Each DNSL anyone had registered for or attended by then, in date
    /// order, with how many SSAs had.
    pub days: Vec<DnslDay>,
    /// Each SSA who had registered for or attended one, those who attended
    /// most first, then those who registered for most, then by address.
    pub people: Vec<DnslPerson>,
}

impl DnslProgress {
    /// How many SSAs had registered for at least one DNSL.
    pub fn registered(&self) -> usize {
        self.people
            .iter()
            .filter(|person| person.registered > 0)
            .count()
    }

    /// How many SSAs had attended at least one DNSL.
    pub fn attended(&self) -> usize {
        self.people
            .iter()
            .filter(|person| person.attended > 0)
            .count()
    }

    /// The DNSL figures of the SSA with this roster address, if they have
    /// any.
    pub fn person(&self, address: &str) -> Option<&DnslPerson> {
        self.people.iter().find(|person| person.address == address)
    }
}

/// One DNSL, by its day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DnslDay {
    pub day: Day,
    /// How many SSAs had registered for it.
    pub registered: usize,
    /// How many SSAs had attended it; `None` while it is still to come.
    pub attended: Option<usize>,
}

/// One SSA's DNSLs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DnslPerson {
    /// Their roster address.
    pub address: String,
    /// How many DNSLs they had registered for.
    pub registered: usize,
    /// How many DNSLs they had attended.
    pub attended: usize,
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;

    fn day(year: i32, month: u32, d: u32) -> Day {
        Day::new(year, month, d).unwrap()
    }

    fn occurrence(id: &str, on: Day) -> Occurrence {
        Occurrence {
            id: id.to_string(),
            day: on,
        }
    }

    fn registrant(id: &str, email: &str, registered: Day, occurrences: &[&str]) -> Registrant {
        Registrant {
            id: id.to_string(),
            email: email.to_string(),
            registered,
            occurrences: occurrences.iter().map(|id| id.to_string()).collect(),
        }
    }

    fn attendee(registrant: &str, email: &str, joined: Day) -> Attendee {
        Attendee {
            registrant: registrant.to_string(),
            email: email.to_string(),
            joined,
        }
    }

    /// Everyone counts as themself, an SSA.
    fn everyone(address: &str) -> BTreeSet<String> {
        BTreeSet::from([address.to_string()])
    }

    #[test]
    fn only_webinars_named_as_dnsl_count() {
        check!(is_dnsl("Do NASA Science LIVE! [December Save the Date]"));
        check!(is_dnsl(
            "Do NASA Science Live: Help Scientists See Space Better"
        ));
        check!(!is_dnsl("LAP Tech Check"));

        let dnsl = Dnsl::new([Webinar {
            topic: String::from("Game Night for Science"),
            occurrences: vec![occurrence("", day(2026, 4, 16))],
            registrants: vec![registrant("r", "a@example.org", day(2026, 4, 1), &[])],
            sessions: Vec::new(),
        }]);

        check!(dnsl.as_of(day(2026, 12, 1), everyone) == DnslProgress::default());
    }

    #[test]
    fn webinars_for_the_same_day_are_one_dnsl() {
        let dnsl = Dnsl::new([
            Webinar {
                topic: String::from("Do NASA Science LIVE! [December Save the Date]"),
                occurrences: vec![
                    occurrence("1", day(2026, 12, 17)),
                    occurrence("2", day(2026, 12, 17)),
                ],
                registrants: vec![registrant("r1", "A@example.org ", day(2026, 11, 20), &[])],
                sessions: Vec::new(),
            },
            Webinar {
                topic: String::from("Do NASA Science LIVE! Event Registrations"),
                occurrences: vec![
                    occurrence("3", day(2026, 12, 17)),
                    occurrence("4", day(2027, 1, 21)),
                ],
                registrants: vec![
                    registrant("r2", "a@example.org", day(2026, 11, 25), &["3", "4"]),
                    registrant("r3", "b@example.org", day(2026, 11, 25), &["4"]),
                ],
                sessions: Vec::new(),
            },
        ]);
        let progress = dnsl.as_of(day(2026, 12, 1), everyone);

        check!(
            progress.days
                == [
                    DnslDay {
                        day: day(2026, 12, 17),
                        registered: 1,
                        attended: None,
                    },
                    DnslDay {
                        day: day(2027, 1, 21),
                        registered: 2,
                        attended: None,
                    },
                ]
        );
        check!(
            progress.person("a@example.org")
                == Some(&DnslPerson {
                    address: String::from("a@example.org"),
                    registered: 2,
                    attended: 0,
                })
        );
        check!(progress.registered() == 2);
        check!(progress.attended() == 0);
    }

    #[test]
    fn a_registration_counts_from_the_day_it_was_made() {
        let dnsl = Dnsl::new([Webinar {
            topic: String::from("Do NASA Science LIVE"),
            occurrences: vec![occurrence("", day(2026, 11, 19))],
            registrants: vec![registrant("r", "a@example.org", day(2026, 11, 10), &[])],
            sessions: Vec::new(),
        }]);

        check!(dnsl.as_of(day(2026, 11, 9), everyone) == DnslProgress::default());
        check!(dnsl.as_of(day(2026, 11, 10), everyone).registered() == 1);
    }

    #[test]
    fn attendees_are_matched_by_the_address_they_registered_with() {
        let dnsl = Dnsl::new([Webinar {
            topic: String::from("Do NASA Science LIVE"),
            occurrences: vec![occurrence("", day(2026, 11, 19))],
            registrants: vec![registrant("r", "ssa@example.org", day(2026, 11, 1), &[])],
            sessions: vec![Session {
                day: day(2026, 11, 19),
                attendees: vec![
                    attendee("r", "personal@example.org", day(2026, 11, 19)),
                    attendee("r", "personal@example.org", day(2026, 11, 19)),
                    attendee("", "walk-in@example.org", day(2026, 11, 19)),
                    attendee("", "", day(2026, 11, 19)),
                ],
            }],
        }]);
        let progress = dnsl.as_of(day(2026, 11, 30), everyone);

        check!(
            progress.days
                == [DnslDay {
                    day: day(2026, 11, 19),
                    registered: 1,
                    attended: Some(2),
                }]
        );
        check!(progress.person("ssa@example.org").unwrap().attended == 1);
        check!(progress.person("personal@example.org").is_none());
        check!(progress.attended() == 2);
    }

    #[test]
    fn a_rehearsal_on_another_day_is_left_out() {
        let dnsl = Dnsl::new([Webinar {
            topic: String::from("Do NASA Science LIVE"),
            occurrences: vec![occurrence("", day(2026, 11, 19))],
            registrants: vec![registrant("r", "ssa@example.org", day(2026, 11, 1), &[])],
            sessions: vec![Session {
                day: day(2026, 11, 18),
                attendees: vec![attendee("r", "", day(2026, 11, 18))],
            }],
        }]);
        let progress = dnsl.as_of(day(2026, 11, 30), everyone);

        check!(progress.days.len() == 1);
        check!(progress.days[0].day == day(2026, 11, 19));
        check!(progress.days[0].attended == Some(0));
        check!(progress.attended() == 0);
    }

    #[test]
    fn without_a_schedule_a_session_counts_when_a_registrant_joined() {
        let session = |registrant: &str, on: Day| Session {
            day: on,
            attendees: vec![attendee(registrant, "a@example.org", on)],
        };
        let dnsl = Dnsl::new([Webinar {
            topic: String::from("Do NASA Science LIVE office hours"),
            occurrences: Vec::new(),
            registrants: vec![registrant("r", "a@example.org", day(2026, 11, 1), &[])],
            sessions: vec![
                session("", day(2026, 11, 18)),
                session("r", day(2026, 11, 19)),
            ],
        }]);
        let progress = dnsl.as_of(day(2026, 11, 30), everyone);

        check!(
            progress.days
                == [DnslDay {
                    day: day(2026, 11, 19),
                    registered: 0,
                    attended: Some(1),
                }]
        );
    }

    #[test]
    fn only_ssas_are_counted_under_their_roster_address() {
        let dnsl = Dnsl::new([Webinar {
            topic: String::from("Do NASA Science LIVE"),
            occurrences: vec![occurrence("", day(2026, 11, 19))],
            registrants: vec![
                registrant("r1", "work@example.org", day(2026, 11, 1), &[]),
                registrant("r2", "public@example.org", day(2026, 11, 1), &[]),
            ],
            sessions: Vec::new(),
        }]);
        let progress = dnsl.as_of(day(2026, 11, 30), |address| {
            if address == "work@example.org" {
                BTreeSet::from([String::from("roster@example.org")])
            } else {
                BTreeSet::new()
            }
        });

        check!(progress.days[0].registered == 1);
        check!(progress.people.len() == 1);
        check!(progress.people[0].address == "roster@example.org");
    }

    #[test]
    fn a_registration_for_a_webinar_with_no_schedule_belongs_to_no_day() {
        let dnsl = Dnsl::new([Webinar {
            topic: String::from("Do NASA Science LIVE office hours"),
            occurrences: Vec::new(),
            registrants: vec![registrant("r", "a@example.org", day(2026, 11, 1), &[])],
            sessions: Vec::new(),
        }]);
        let progress = dnsl.as_of(day(2026, 11, 30), everyone);

        check!(progress.days.is_empty());
        check!(progress.registered() == 1);
        check!(progress.people[0].registered == 1);
    }

    #[test]
    fn those_who_attended_most_come_first() {
        let dnsl = Dnsl::new([Webinar {
            topic: String::from("Do NASA Science LIVE"),
            occurrences: vec![
                occurrence("1", day(2026, 10, 15)),
                occurrence("2", day(2026, 11, 19)),
            ],
            registrants: vec![
                registrant("r1", "a@example.org", day(2026, 10, 1), &[]),
                registrant("r2", "b@example.org", day(2026, 10, 1), &[]),
                registrant("r3", "c@example.org", day(2026, 10, 1), &["1"]),
            ],
            sessions: vec![
                Session {
                    day: day(2026, 10, 15),
                    attendees: vec![
                        attendee("r2", "", day(2026, 10, 15)),
                        attendee("r3", "", day(2026, 10, 15)),
                    ],
                },
                Session {
                    day: day(2026, 11, 19),
                    attendees: vec![attendee("r2", "", day(2026, 11, 19))],
                },
            ],
        }]);
        let progress = dnsl.as_of(day(2026, 11, 30), everyone);

        check!(
            progress
                .people
                .iter()
                .map(|p| (p.address.as_str(), p.registered, p.attended))
                .collect::<Vec<_>>()
                == [
                    ("b@example.org", 2, 2),
                    ("c@example.org", 1, 1),
                    ("a@example.org", 2, 0),
                ]
        );
    }
}
