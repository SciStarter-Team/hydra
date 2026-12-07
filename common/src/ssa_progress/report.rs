//! How far NASA's Solar System Ambassadors have got through SciStarter's
//! trainings, counted once per person, as of any day.
//!
//! NASA supplies the roster of Solar System Ambassadors (SSAs) as a list of
//! addresses, and sends its complete list again from time to time. Each list
//! is kept as a dated [`Roster`], and the roster in force on a day is the
//! newest one dated on or before it. An SSA is on SciStarter when an
//! account's sign-in or contact address is on a roster. The caller reads,
//! from its own database, the day each such account reached each
//! [`Milestone`] and hands them in, one entry per account, to
//! [`History::new`].
//!
//! **One person, one roster address.** A person is identified by the roster
//! address, never by the account: someone who signed up twice under the same
//! address is still one Ambassador, and reached a milestone on the first day
//! either account did. The page and the CSV show only roster addresses.
//! Those are the addresses NASA gave us, so the report tells its readers
//! nothing about how to reach anyone that they did not already know.
//!
//! **As of a day.** [`History::as_of`] answers for the end of any day (UTC),
//! counting the people on the roster in force that day who had reached each
//! milestone by then. The table, the CSV and every point on the chart come
//! from it. A day before the first roster is answered with the first roster,
//! the earliest list there is, and the page names the roster it used.
//!
//! **Shared file.** Byte-identical in orrery
//! (`src/staff/ssa_progress/report.rs`) and hydra
//! (`common/src/ssa_progress/report.rs`), as is every other file beside it.
//! Each site's adapter reads the rosters and the milestones and decides who
//! is signed in; these files decide who counts and who may look.

use std::collections::{BTreeMap, BTreeSet};

use super::super::report_kit::day::Day;
use super::super::report_kit::month::Month;

/// A step through SciStarter's trainings, in the order the report lists
/// them.
///
/// They are not assumed to be nested. Most people reach them in this order,
/// but each is read and counted on its own, so a count never claims more
/// than the records show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Milestone {
    /// Has a SciStarter account.
    Account,
    /// Finished the Foundations of Citizen Science training module.
    FoundationsTraining,
    /// Earned the Foundations badge, by finishing the steps that follow the
    /// module.
    FoundationsBadge,
    /// Earned the Citizen Science Champion certificate, by completing
    /// Champion training.
    ChampionCertificate,
    /// Applied, was accepted, and became a SciStarter Ambassador.
    Ambassador,
}

impl Milestone {
    pub const ALL: [Milestone; 5] = [
        Milestone::Account,
        Milestone::FoundationsTraining,
        Milestone::FoundationsBadge,
        Milestone::ChampionCertificate,
        Milestone::Ambassador,
    ];

    /// The report's name for the people who have reached it.
    pub fn label(self) -> &'static str {
        match self {
            Milestone::Account => "SSAs with SciStarter accounts",
            Milestone::FoundationsTraining => "SSAs completed Foundations training",
            Milestone::FoundationsBadge => "SSAs earned Foundations badge",
            Milestone::ChampionCertificate => "SSAs earned Champion certificate",
            Milestone::Ambassador => "SSAs completed Ambassador process",
        }
    }

    /// What reaching it means, and the day it is dated by, in a sentence or
    /// two.
    pub fn definition(self) -> &'static str {
        match self {
            Milestone::Account => {
                "A SciStarter account's sign-in or contact address is on NASA's roster. Dated by the day the account was made."
            }
            Milestone::FoundationsTraining => {
                "Finished the Foundations of Citizen Science training module. Dated by the earliest record of finishing it."
            }
            Milestone::FoundationsBadge => {
                "Finished the steps after the Foundations module that earn its badge. Dated by the day the badge was granted, so badges granted in arrears on 9 Oct 2026, to people who had finished earlier, count from that day."
            }
            Milestone::ChampionCertificate => {
                "Completed Citizen Science Champion training and received its certificate. Dated by the certificate."
            }
            Milestone::Ambassador => {
                "Applied, was accepted, and became a SciStarter Ambassador. Dated by the day they became one."
            }
        }
    }

    /// A short name for it, for CSV headings and element ids.
    pub fn key(self) -> &'static str {
        match self {
            Milestone::Account => "account",
            Milestone::FoundationsTraining => "foundations_training",
            Milestone::FoundationsBadge => "foundations_badge",
            Milestone::ChampionCertificate => "champion_certificate",
            Milestone::Ambassador => "ambassador",
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// The day one account, or one person, first reached each milestone.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Reached([Option<Day>; Milestone::ALL.len()]);

impl Reached {
    /// An account's milestones: it reached [`Milestone::Account`] the day it
    /// was made, `joined`, and each of `milestones` on the day given, if any.
    pub fn of_account(joined: Day, milestones: &[(Milestone, Option<Day>)]) -> Reached {
        let mut reached = Reached::default();
        reached.0[Milestone::Account.index()] = Some(joined);

        for (milestone, day) in milestones {
            reached.0[milestone.index()] = *day;
        }

        reached
    }

    /// The day `milestone` was first reached, if it has been.
    pub fn when(self, milestone: Milestone) -> Option<Day> {
        self.0[milestone.index()]
    }

    /// Each milestone on the earlier of the two days it was reached.
    fn earliest(self, other: Reached) -> Reached {
        let mut out = self;

        for (mine, theirs) in out.0.iter_mut().zip(other.0) {
            *mine = match (*mine, theirs) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
        }

        out
    }

    /// Only the milestones reached by the end of `day`.
    fn by(self, day: Day) -> Reached {
        Reached(self.0.map(|when| when.filter(|when| *when <= day)))
    }
}

/// One of NASA's rosters: the addresses on it, as of the day it describes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Roster {
    pub as_of: Day,
    /// In lower case, trimmed, without blanks.
    pub addresses: BTreeSet<String>,
}

impl Roster {
    /// The roster of `addresses` as of `as_of`, each address put in the
    /// form the report compares.
    pub fn new(as_of: Day, addresses: impl IntoIterator<Item = String>) -> Roster {
        Roster {
            as_of,
            addresses: addresses
                .into_iter()
                .map(|address| normalize(&address))
                .filter(|address| !address.is_empty())
                .collect(),
        }
    }
}

/// An address as the report compares it.
pub fn normalize(address: &str) -> String {
    address.trim().to_lowercase()
}

/// Every roster, and every SSA who has an account, with the day they reached
/// each milestone.
#[derive(Debug, Default)]
pub struct History {
    /// In the order they were loaded. Of two rosters dated the same day, the
    /// one loaded later is the one in force.
    rosters: Vec<Roster>,
    /// Everyone on any roster with an account, by roster address.
    people: BTreeMap<String, Reached>,
}

impl History {
    /// The history of `rosters`, given in the order they were loaded, and of
    /// `accounts`: per-account milestones, each paired with the roster
    /// address that account matched. An account that matched two roster
    /// addresses is given once for each.
    pub fn new(
        rosters: impl IntoIterator<Item = Roster>,
        accounts: impl IntoIterator<Item = (String, Reached)>,
    ) -> History {
        let mut people: BTreeMap<String, Reached> = BTreeMap::new();

        for (address, reached) in accounts {
            let address = normalize(&address);

            if address.is_empty() {
                continue;
            }

            people
                .entry(address)
                .and_modify(|person| *person = person.earliest(reached))
                .or_insert(reached);
        }

        History {
            rosters: rosters.into_iter().collect(),
            people,
        }
    }

    /// Every roster, in the order they were loaded.
    pub fn rosters(&self) -> &[Roster] {
        &self.rosters
    }

    /// Which roster, by its place in [`History::rosters`], is the newest,
    /// of those dated on or before `by` if it is given. This is the rule
    /// that decides which roster is in force; everything else here asks it.
    fn newest(&self, by: Option<Day>) -> Option<usize> {
        self.rosters
            .iter()
            .enumerate()
            .filter(|(_, roster)| by.is_none_or(|by| roster.as_of <= by))
            // The last of equals, so the later loaded of two same-day rosters.
            .max_by_key(|(_, roster)| roster.as_of)
            .map(|(index, _)| index)
    }

    /// Which roster, by its place in [`History::rosters`], is the newest
    /// dated on or before `day`, if any is.
    pub fn roster_index_dated_by(&self, day: Day) -> Option<usize> {
        self.newest(Some(day))
    }

    /// Which roster, by its place in [`History::rosters`], is in force
    /// today: the newest of all.
    pub fn current_index(&self) -> Option<usize> {
        self.newest(None)
    }

    /// The newest roster, which is the one in force today.
    pub fn current(&self) -> Option<&Roster> {
        self.current_index().map(|index| &self.rosters[index])
    }

    /// The newest roster dated on or before `day`, if any is.
    pub fn roster_dated_by(&self, day: Day) -> Option<&Roster> {
        self.roster_index_dated_by(day)
            .map(|index| &self.rosters[index])
    }

    /// The roster in force on `day`: the newest dated on or before it, or
    /// before every roster, the first. `None` only when there are none.
    pub fn roster_on(&self, day: Day) -> Option<&Roster> {
        self.roster_dated_by(day).or_else(|| {
            self.rosters
                .iter()
                .rev()
                // The last of equals, as above.
                .min_by_key(|roster| roster.as_of)
        })
    }

    /// How far the SSAs had got by the end of `day`.
    pub fn as_of(&self, day: Day) -> Progress {
        let Some(roster) = self.roster_on(day) else {
            return Progress {
                roster_as_of: None,
                roster_size: 0,
                members: Vec::new(),
            };
        };

        let members = roster
            .addresses
            .iter()
            .filter_map(|address| {
                let reached = self.people.get(address)?.by(day);

                reached.when(Milestone::Account).map(|_| Member {
                    address: address.clone(),
                    reached,
                })
            })
            .collect();

        Progress {
            roster_as_of: Some(roster.as_of),
            roster_size: roster.addresses.len(),
            members,
        }
    }

    /// How far the SSAs had got by the end of each of `months`.
    pub fn month_ends(&self, months: &[Month]) -> Vec<MonthEnd> {
        months
            .iter()
            .map(|&month| {
                let progress = self.as_of(Day::last_of(month));

                MonthEnd {
                    month,
                    roster_size: progress.roster_size,
                    counts: Milestone::ALL.map(|milestone| progress.count(milestone)),
                }
            })
            .collect()
    }
}

/// The SSAs as of one day.
#[derive(Debug)]
pub struct Progress {
    /// The date of the roster in force that day; `None` when no roster has
    /// been loaded.
    pub roster_as_of: Option<Day>,
    /// How many distinct addresses are on that roster.
    pub roster_size: usize,
    /// One per roster address that had an account by then, ordered by
    /// address, with only the milestones reached by then.
    pub members: Vec<Member>,
}

/// An SSA with a SciStarter account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// Their roster address, in lower case.
    pub address: String,
    /// The day any of their accounts first reached each milestone.
    pub reached: Reached,
}

impl Progress {
    /// The roster addresses of the people who had reached `milestone`, in
    /// order.
    pub fn addresses(&self, milestone: Milestone) -> impl Iterator<Item = &str> {
        self.members
            .iter()
            .filter(move |member| member.reached.when(milestone).is_some())
            .map(|member| member.address.as_str())
    }

    /// How many people had reached `milestone`.
    pub fn count(&self, milestone: Milestone) -> usize {
        self.addresses(milestone).count()
    }

    /// Everyone, one row per person: their roster address, then under each
    /// milestone the day they reached it (`YYYY-MM-DD`), blank if they had
    /// not.
    pub fn csv(&self) -> Result<Vec<u8>, csv::Error> {
        let mut writer = csv::WriterBuilder::new()
            .terminator(csv::Terminator::CRLF)
            .from_writer(vec![]);

        let mut heading = vec!["email"];
        heading.extend(Milestone::ALL.iter().map(|milestone| milestone.key()));
        writer.write_record(&heading)?;

        for member in &self.members {
            let mut row = vec![member.address.clone()];
            row.extend(Milestone::ALL.iter().map(|milestone| {
                member
                    .reached
                    .when(*milestone)
                    .map(|day| day.to_string())
                    .unwrap_or_default()
            }));
            writer.write_record(&row)?;
        }

        writer
            .into_inner()
            .map_err(|err| csv::Error::from(err.into_error()))
    }
}

/// How far the SSAs had got by the end of one month.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonthEnd {
    pub month: Month,
    /// The size of the roster in force on the month's last day.
    pub roster_size: usize,
    /// How many had reached each milestone, in [`Milestone::ALL`]'s order.
    pub counts: [usize; Milestone::ALL.len()],
}

impl MonthEnd {
    pub fn count(&self, milestone: Milestone) -> usize {
        self.counts[milestone.index()]
    }
}

/// The accounts outside SciStarter's staff that may see the report, by the
/// address they sign in with. Granting someone access means a change here,
/// so that every grant is reviewed and recorded.
///
/// Whoever first holds an address as an account's sign-in owns it here, so
/// add an address only once its owner has an account under it.
pub const PARTNERS: &[&str] = &[
    // Sarah Marcotte, who coordinates the Solar System Ambassadors at JPL.
    "sarah.s.marcotte@jpl.nasa.gov",
];

/// Whether an account may see the report: staff may, and so may the
/// [`PARTNERS`]. `sign_in_address` is the address the account signs in with.
pub fn may_view(is_staff: bool, sign_in_address: &str) -> bool {
    is_staff
        || PARTNERS
            .iter()
            .any(|partner| partner.eq_ignore_ascii_case(sign_in_address.trim()))
}

/// Whether an account may load a new roster: staff only. The partners see
/// the report, but the rosters reach it through SciStarter's staff.
pub fn may_upload(is_staff: bool) -> bool {
    is_staff
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;

    fn day(year: i32, month: u32, d: u32) -> Day {
        Day::new(year, month, d).unwrap()
    }

    fn roster(as_of: Day, addresses: &[&str]) -> Roster {
        Roster::new(as_of, addresses.iter().map(|a| a.to_string()))
    }

    /// An account made on `joined` that reached each of `milestones` on the
    /// day given.
    fn account(joined: Day, milestones: &[(Milestone, Day)]) -> Reached {
        Reached::of_account(
            joined,
            &milestones
                .iter()
                .map(|(milestone, day)| (*milestone, Some(*day)))
                .collect::<Vec<_>>(),
        )
    }

    fn today() -> Day {
        day(2026, 12, 7)
    }

    #[test]
    fn every_account_has_an_account_from_the_day_it_was_made() {
        let reached = Reached::of_account(day(2025, 1, 2), &[(Milestone::FoundationsBadge, None)]);

        check!(reached.when(Milestone::Account) == Some(day(2025, 1, 2)));
        check!(reached.when(Milestone::FoundationsBadge).is_none());
    }

    #[test]
    fn a_person_with_two_accounts_is_counted_once_from_the_first_day_either_reached_it() {
        let history = History::new(
            [roster(day(2025, 12, 1), &["ssa@example.org"])],
            [
                (
                    String::from("ssa@example.org"),
                    account(
                        day(2024, 3, 1),
                        &[(Milestone::FoundationsTraining, day(2025, 6, 1))],
                    ),
                ),
                (
                    String::from("SSA@example.org "),
                    account(
                        day(2025, 1, 1),
                        &[
                            (Milestone::FoundationsTraining, day(2025, 2, 1)),
                            (Milestone::ChampionCertificate, day(2025, 3, 1)),
                        ],
                    ),
                ),
            ],
        );
        let progress = history.as_of(today());

        check!(progress.members.len() == 1);
        check!(progress.count(Milestone::Account) == 1);
        check!(progress.count(Milestone::ChampionCertificate) == 1);
        check!(progress.count(Milestone::Ambassador) == 0);

        let reached = progress.members[0].reached;
        check!(reached.when(Milestone::Account) == Some(day(2024, 3, 1)));
        check!(reached.when(Milestone::FoundationsTraining) == Some(day(2025, 2, 1)));
        check!(progress.addresses(Milestone::Account).collect::<Vec<_>>() == ["ssa@example.org"]);
    }

    #[test]
    fn milestones_count_from_the_end_of_the_day_they_were_reached() {
        let history = History::new(
            [roster(day(2025, 1, 1), &["a@example.org", "b@example.org"])],
            [
                (
                    String::from("a@example.org"),
                    account(
                        day(2025, 2, 1),
                        &[(Milestone::Ambassador, day(2025, 5, 10))],
                    ),
                ),
                (String::from("b@example.org"), account(day(2025, 4, 1), &[])),
            ],
        );

        let before = history.as_of(day(2025, 3, 31));
        check!(before.count(Milestone::Account) == 1);
        check!(before.count(Milestone::Ambassador) == 0);

        check!(history.as_of(day(2025, 5, 9)).count(Milestone::Ambassador) == 0);
        check!(history.as_of(day(2025, 5, 10)).count(Milestone::Ambassador) == 1);

        let after = history.as_of(today());
        check!(after.addresses(Milestone::Ambassador).collect::<Vec<_>>() == ["a@example.org"]);
        check!(
            after.addresses(Milestone::Account).collect::<Vec<_>>()
                == ["a@example.org", "b@example.org"]
        );
    }

    #[test]
    fn a_milestone_reached_later_is_not_shown_as_of_an_earlier_day() {
        let history = History::new(
            [roster(day(2025, 1, 1), &["a@example.org"])],
            [(
                String::from("a@example.org"),
                account(
                    day(2025, 2, 1),
                    &[(Milestone::FoundationsBadge, day(2025, 6, 1))],
                ),
            )],
        );
        let progress = history.as_of(day(2025, 3, 1));

        check!(
            progress.members[0]
                .reached
                .when(Milestone::FoundationsBadge)
                .is_none()
        );
    }

    #[test]
    fn each_day_uses_the_newest_roster_dated_by_then() {
        let history = History::new(
            [
                roster(
                    day(2026, 6, 1),
                    &["stayed@example.org", "joined@example.org"],
                ),
                roster(
                    day(2025, 12, 1),
                    &["stayed@example.org", "left@example.org"],
                ),
            ],
            [
                (
                    String::from("stayed@example.org"),
                    account(day(2025, 1, 1), &[]),
                ),
                (
                    String::from("left@example.org"),
                    account(day(2025, 1, 1), &[]),
                ),
                (
                    String::from("joined@example.org"),
                    account(day(2025, 1, 1), &[]),
                ),
            ],
        );

        let december = history.as_of(day(2026, 5, 31));
        check!(december.roster_as_of == Some(day(2025, 12, 1)));
        check!(
            december.addresses(Milestone::Account).collect::<Vec<_>>()
                == ["left@example.org", "stayed@example.org"]
        );

        let june = history.as_of(day(2026, 6, 1));
        check!(june.roster_as_of == Some(day(2026, 6, 1)));
        check!(
            june.addresses(Milestone::Account).collect::<Vec<_>>()
                == ["joined@example.org", "stayed@example.org"]
        );

        check!(history.current().map(|r| r.as_of) == Some(day(2026, 6, 1)));
    }

    #[test]
    fn before_the_first_roster_the_first_roster_is_used() {
        let history = History::new(
            [roster(day(2025, 12, 1), &["a@example.org"])],
            [(String::from("a@example.org"), account(day(2024, 1, 1), &[]))],
        );
        let progress = history.as_of(day(2024, 6, 30));

        check!(progress.roster_as_of == Some(day(2025, 12, 1)));
        check!(progress.count(Milestone::Account) == 1);
    }

    #[test]
    fn the_current_roster_is_found_by_its_place_in_load_order() {
        let history = History::new(
            [
                roster(day(2026, 6, 1), &["b@example.org"]),
                roster(day(2025, 12, 1), &["a@example.org"]),
            ],
            [],
        );

        check!(history.current_index() == Some(0));
        check!(history.roster_index_dated_by(day(2026, 1, 1)) == Some(1));
        check!(history.roster_index_dated_by(day(2025, 1, 1)).is_none());
        check!(History::default().current_index().is_none());
    }

    #[test]
    fn of_two_rosters_dated_the_same_day_the_later_loaded_is_in_force() {
        let history = History::new(
            [
                roster(day(2026, 6, 1), &["mistake@example.org"]),
                roster(day(2026, 6, 1), &["fixed@example.org", "too@example.org"]),
            ],
            [],
        );

        check!(history.as_of(today()).roster_size == 2);
        check!(
            history
                .current()
                .unwrap()
                .addresses
                .contains("fixed@example.org")
        );
    }

    #[test]
    fn with_no_roster_there_is_nobody() {
        let history = History::new([], [(String::from("a@example.org"), account(today(), &[]))]);
        let progress = history.as_of(today());

        check!(progress.roster_as_of.is_none());
        check!(progress.roster_size == 0);
        check!(progress.members.is_empty());
    }

    #[test]
    fn a_roster_counts_each_address_once_in_one_form() {
        let r = roster(
            day(2025, 12, 1),
            &[" A@Example.org", "a@example.org", "", "b@example.org"],
        );

        check!(r.addresses.len() == 2);
        check!(r.addresses.contains("a@example.org"));
    }

    #[test]
    fn a_blank_address_is_nobody() {
        let history = History::new(
            [roster(day(2025, 1, 1), &["a@example.org"])],
            [(String::from("  "), account(day(2025, 1, 1), &[]))],
        );

        check!(history.as_of(today()).members.is_empty());
    }

    #[test]
    fn each_month_is_counted_at_its_end() {
        let history = History::new(
            [
                roster(day(2025, 1, 1), &["a@example.org"]),
                roster(day(2025, 3, 15), &["a@example.org", "b@example.org"]),
            ],
            [
                (
                    String::from("a@example.org"),
                    account(
                        day(2025, 1, 10),
                        &[(Milestone::FoundationsTraining, day(2025, 2, 28))],
                    ),
                ),
                (
                    String::from("b@example.org"),
                    account(day(2025, 3, 31), &[]),
                ),
            ],
        );
        let months = [
            Month::new(2025, 1).unwrap(),
            Month::new(2025, 2).unwrap(),
            Month::new(2025, 3).unwrap(),
        ];
        let ends = history.month_ends(&months);

        check!(ends.iter().map(|e| e.roster_size).collect::<Vec<_>>() == [1, 1, 2]);
        check!(
            ends.iter()
                .map(|e| e.count(Milestone::Account))
                .collect::<Vec<_>>()
                == [1, 1, 2]
        );
        check!(
            ends.iter()
                .map(|e| e.count(Milestone::FoundationsTraining))
                .collect::<Vec<_>>()
                == [0, 1, 1]
        );
    }

    #[test]
    fn the_csv_has_a_row_per_person_and_the_day_of_each_milestone() {
        let history = History::new(
            [roster(day(2025, 1, 1), &["ssa@example.org"])],
            [(
                String::from("ssa@example.org"),
                account(
                    day(2025, 1, 2),
                    &[
                        (Milestone::FoundationsTraining, day(2025, 2, 3)),
                        (Milestone::FoundationsBadge, day(2025, 2, 4)),
                        (Milestone::Ambassador, day(2026, 1, 1)),
                    ],
                ),
            )],
        );
        let csv = String::from_utf8(history.as_of(day(2025, 12, 31)).csv().unwrap()).unwrap();

        check!(
            csv == "email,account,foundations_training,foundations_badge,champion_certificate,ambassador\r\n\
                    ssa@example.org,2025-01-02,2025-02-03,2025-02-04,,\r\n"
        );
    }

    #[test]
    fn staff_and_partners_may_view_and_no_one_else() {
        check!(may_view(true, "anyone@example.org"));
        check!(may_view(false, "Sarah.S.Marcotte@jpl.nasa.gov"));
        check!(!may_view(false, "anyone@example.org"));
        check!(!may_view(false, ""));
    }

    #[test]
    fn only_staff_may_load_a_roster() {
        check!(may_upload(true));
        check!(!may_upload(false));
    }
}
