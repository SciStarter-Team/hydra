//! How far NASA's Solar System Ambassadors have got through SciStarter's
//! trainings, counted once per person.
//!
//! NASA supplies the roster of Solar System Ambassadors (SSAs) as a list of
//! addresses. An SSA is on SciStarter when an account's sign-in or contact
//! address is on that roster. Each such account has reached some of the
//! [`Milestone`]s; the caller reads which from its own database and hands
//! them in, one entry per account, to [`Progress::collect`].
//!
//! **One person, one roster address.** A person is identified by the roster
//! address, never by the account: someone who signed up twice under the same
//! address is still one Ambassador, and has reached a milestone if either
//! account has. The page and the CSV show only roster addresses. Those are
//! the addresses NASA gave us, so the report tells its readers nothing about
//! how to reach anyone that they did not already know.
//!
//! **Shared file.** Byte-identical in orrery
//! (`src/staff/ssa_progress/report.rs`) and hydra
//! (`common/src/ssa_progress/report.rs`), as are `page.rs` and `page.html`
//! beside it. Each site's adapter reads the roster and the milestones and
//! decides who is signed in; this file decides who counts and who may look.

use std::collections::BTreeMap;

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
    /// Applied, and was accepted, as a SciStarter Ambassador.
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

    /// What reaching it means, in a sentence.
    pub fn definition(self) -> &'static str {
        match self {
            Milestone::Account => {
                "A SciStarter account's sign-in or contact address is on NASA's roster."
            }
            Milestone::FoundationsTraining => {
                "Finished the Foundations of Citizen Science training module."
            }
            Milestone::FoundationsBadge => {
                "Finished the steps after the Foundations module that earn its badge."
            }
            Milestone::ChampionCertificate => {
                "Completed Citizen Science Champion training and received its certificate."
            }
            Milestone::Ambassador => "Applied, and was accepted, as a SciStarter Ambassador.",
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

    fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// The milestones one account, or one person, has reached.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Milestones(u8);

impl Milestones {
    /// An account's milestones. Every account has reached
    /// [`Milestone::Account`]; the rest are those whose flag is set.
    pub fn of_account(reached: &[(Milestone, bool)]) -> Milestones {
        reached.iter().filter(|(_, reached)| *reached).fold(
            Milestones(Milestone::Account.bit()),
            |set, (milestone, _)| Milestones(set.0 | milestone.bit()),
        )
    }

    pub fn contains(self, milestone: Milestone) -> bool {
        self.0 & milestone.bit() != 0
    }

    fn union(self, other: Milestones) -> Milestones {
        Milestones(self.0 | other.0)
    }
}

/// An SSA with a SciStarter account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// Their roster address, in lower case.
    pub address: String,
    /// What any of their accounts has reached.
    pub reached: Milestones,
}

/// Every SSA with a SciStarter account, and how far each has got.
#[derive(Debug, Default)]
pub struct Progress {
    /// How many distinct addresses are on the roster.
    pub roster_size: usize,
    /// One per roster address that has an account, ordered by address.
    pub members: Vec<Member>,
}

impl Progress {
    /// Folds per-account milestones, each paired with the roster address
    /// that account matched, into one entry per person. An account that
    /// matched two roster addresses is given once for each.
    pub fn collect(
        roster_size: usize,
        accounts: impl IntoIterator<Item = (String, Milestones)>,
    ) -> Progress {
        let mut by_address: BTreeMap<String, Milestones> = BTreeMap::new();

        for (address, reached) in accounts {
            let address = address.trim().to_lowercase();

            if address.is_empty() {
                continue;
            }

            let entry = by_address.entry(address).or_default();
            *entry = entry.union(reached);
        }

        Progress {
            roster_size,
            members: by_address
                .into_iter()
                .map(|(address, reached)| Member { address, reached })
                .collect(),
        }
    }

    /// The roster addresses of the people who have reached `milestone`, in
    /// order.
    pub fn addresses(&self, milestone: Milestone) -> impl Iterator<Item = &str> {
        self.members
            .iter()
            .filter(move |member| member.reached.contains(milestone))
            .map(|member| member.address.as_str())
    }

    /// Everyone, one row per person: their roster address, then `yes` under
    /// each milestone they have reached.
    pub fn csv(&self) -> Result<Vec<u8>, csv::Error> {
        let mut writer = csv::WriterBuilder::new()
            .terminator(csv::Terminator::CRLF)
            .from_writer(vec![]);

        let mut heading = vec!["email"];
        heading.extend(Milestone::ALL.iter().map(|milestone| milestone.key()));
        writer.write_record(&heading)?;

        for member in &self.members {
            let mut row = vec![member.address.as_str()];
            row.extend(Milestone::ALL.iter().map(|milestone| {
                if member.reached.contains(*milestone) {
                    "yes"
                } else {
                    ""
                }
            }));
            writer.write_record(&row)?;
        }

        writer
            .into_inner()
            .map_err(|err| csv::Error::from(err.into_error()))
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

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;

    fn count(progress: &Progress, milestone: Milestone) -> usize {
        progress.addresses(milestone).count()
    }

    fn account(reached: &[Milestone]) -> Milestones {
        Milestones::of_account(
            &reached
                .iter()
                .map(|milestone| (*milestone, true))
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn every_account_has_an_account() {
        let reached = Milestones::of_account(&[(Milestone::FoundationsBadge, false)]);

        check!(reached.contains(Milestone::Account));
        check!(!reached.contains(Milestone::FoundationsBadge));
    }

    #[test]
    fn a_person_with_two_accounts_is_counted_once_with_what_either_reached() {
        let progress = Progress::collect(
            10,
            [
                (
                    String::from("ssa@example.org"),
                    account(&[Milestone::FoundationsTraining]),
                ),
                (
                    String::from("SSA@example.org "),
                    account(&[Milestone::ChampionCertificate]),
                ),
            ],
        );

        check!(progress.members.len() == 1);
        check!(count(&progress, Milestone::Account) == 1);
        check!(count(&progress, Milestone::FoundationsTraining) == 1);
        check!(count(&progress, Milestone::ChampionCertificate) == 1);
        check!(count(&progress, Milestone::Ambassador) == 0);
        check!(progress.addresses(Milestone::Account).collect::<Vec<_>>() == ["ssa@example.org"]);
    }

    #[test]
    fn milestones_are_counted_independently() {
        let progress = Progress::collect(
            3,
            [
                (String::from("b@example.org"), account(&[])),
                (
                    String::from("a@example.org"),
                    account(&[Milestone::Ambassador]),
                ),
            ],
        );

        check!(count(&progress, Milestone::Account) == 2);
        check!(count(&progress, Milestone::FoundationsBadge) == 0);
        check!(
            progress
                .addresses(Milestone::Ambassador)
                .collect::<Vec<_>>()
                == ["a@example.org"]
        );
        check!(
            progress.addresses(Milestone::Account).collect::<Vec<_>>()
                == ["a@example.org", "b@example.org"]
        );
    }

    #[test]
    fn a_blank_address_is_nobody() {
        let progress = Progress::collect(1, [(String::from("  "), account(&[]))]);

        check!(progress.members.is_empty());
    }

    #[test]
    fn the_csv_has_a_row_per_person_and_a_column_per_milestone() {
        let progress = Progress::collect(
            2,
            [(
                String::from("ssa@example.org"),
                account(&[Milestone::FoundationsTraining, Milestone::FoundationsBadge]),
            )],
        );
        let csv = String::from_utf8(progress.csv().unwrap()).unwrap();

        check!(
            csv == "email,account,foundations_training,foundations_badge,champion_certificate,ambassador\r\n\
                    ssa@example.org,yes,yes,yes,,\r\n"
        );
    }

    #[test]
    fn staff_and_partners_may_view_and_no_one_else() {
        check!(may_view(true, "anyone@example.org"));
        check!(may_view(false, "Sarah.S.Marcotte@jpl.nasa.gov"));
        check!(!may_view(false, "anyone@example.org"));
        check!(!may_view(false, ""));
    }
}
