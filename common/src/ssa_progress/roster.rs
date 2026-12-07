//! A new roster as staff upload it: the addresses read from NASA's file, and
//! what loading them would change, for staff to check before they do.
//!
//! **Shared file.** Byte-identical in orrery and hydra; see `report.rs`.

use std::collections::BTreeSet;

use super::super::report_kit::day::Day;
use super::super::report_kit::upload::{addresses_in, read_sheets};
use super::report::{History, normalize};

/// The addresses in one uploaded roster.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RosterFile {
    /// Each sheet's name, and how many addresses were found on it, in the
    /// file's order. Staff see these, so that a sheet that should not count
    /// (former Ambassadors, say) is noticed before it is loaded.
    pub sheets: Vec<(String, usize)>,
    /// Every address found on any sheet, normalized, each once.
    pub addresses: BTreeSet<String>,
}

impl RosterFile {
    /// Reads every address in the file named `filename`: a workbook, a CSV
    /// file, or text pasted in its place. Addresses are found in any cell,
    /// so the file needs no particular columns. A file that cannot be read,
    /// or holds no address, is refused with a message for staff.
    pub fn read(filename: &str, bytes: &[u8]) -> Result<RosterFile, String> {
        let mut sheets = Vec::new();
        let mut addresses = BTreeSet::new();

        for sheet in read_sheets(filename, bytes)? {
            let found: BTreeSet<String> = sheet
                .rows
                .iter()
                .flatten()
                .flat_map(|cell| addresses_in(cell))
                .map(|address| normalize(&address))
                .collect();

            sheets.push((sheet.name, found.len()));
            addresses.extend(found);
        }

        if addresses.is_empty() {
            return Err(format!("{filename} holds no email addresses."));
        }

        Ok(RosterFile { sheets, addresses })
    }
}

/// What loading a roster dated `as_of` would change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// The date of the roster it follows: the newest already loaded that is
    /// dated on or before it. `None` if it would be the earliest.
    pub follows: Option<Day>,
    /// Addresses not on the roster it follows.
    pub added: Vec<String>,
    /// Addresses on the roster it follows that it leaves out: people who
    /// have left the program, if the file is NASA's complete list.
    pub dropped: Vec<String>,
    /// How many addresses both share.
    pub kept: usize,
    /// Whether it would become the roster in force today. One dated before
    /// the current roster only fills in history.
    pub becomes_current: bool,
}

impl Change {
    pub fn of(history: &History, as_of: Day, addresses: &BTreeSet<String>) -> Change {
        let previous = history.roster_dated_by(as_of);
        let empty = BTreeSet::new();
        let before = previous.map(|roster| &roster.addresses).unwrap_or(&empty);

        Change {
            follows: previous.map(|roster| roster.as_of),
            added: addresses.difference(before).cloned().collect(),
            dropped: before.difference(addresses).cloned().collect(),
            kept: addresses.intersection(before).count(),
            becomes_current: history
                .current()
                .is_none_or(|current| current.as_of <= as_of),
        }
    }

    /// Whether so much of the roster it follows would go that the file is
    /// probably not NASA's complete list: more than a quarter of it.
    pub fn drops_too_many(&self) -> bool {
        let before = self.kept + self.dropped.len();
        before > 0 && self.dropped.len() * 4 > before
    }
}

#[cfg(test)]
mod tests {
    use super::super::report::Roster;
    use super::*;
    use assert2::check;

    fn day(year: i32, month: u32, d: u32) -> Day {
        Day::new(year, month, d).unwrap()
    }

    fn set(addresses: &[&str]) -> BTreeSet<String> {
        addresses.iter().map(|a| a.to_string()).collect()
    }

    fn history() -> History {
        History::new(
            [
                Roster::new(
                    day(2025, 12, 1),
                    ["a@x.org", "b@x.org", "c@x.org", "d@x.org"].map(String::from),
                ),
                Roster::new(
                    day(2026, 6, 1),
                    ["a@x.org", "b@x.org", "c@x.org", "e@x.org"].map(String::from),
                ),
            ],
            [],
        )
    }

    #[test]
    fn addresses_are_read_from_any_cell_once_each() {
        let file = RosterFile::read(
            "roster.csv",
            b"Name,Email,Notes\nAda,Ada@X.org,\nGrace,grace@x.org,\"also ada@x.org\"\n",
        )
        .unwrap();

        check!(file.addresses == set(&["ada@x.org", "grace@x.org"]));
        check!(file.sheets == vec![(String::from("roster.csv"), 2)]);
    }

    #[test]
    fn pasted_text_is_read_like_a_file() {
        let file =
            RosterFile::read("pasted text", b"ada@x.org\ngrace@x.org; alan@x.org\n").unwrap();

        check!(file.addresses.len() == 3);
    }

    #[test]
    fn a_file_without_addresses_is_refused_by_name() {
        let problem = RosterFile::read("roster.csv", b"Name\nAda\n").unwrap_err();

        check!(problem == "roster.csv holds no email addresses.");
    }

    #[test]
    fn a_new_roster_is_compared_with_the_current_one() {
        let change = Change::of(
            &history(),
            day(2026, 12, 1),
            &set(&["a@x.org", "b@x.org", "f@x.org"]),
        );

        check!(change.follows == Some(day(2026, 6, 1)));
        check!(change.added == vec!["f@x.org"]);
        check!(change.dropped == vec!["c@x.org", "e@x.org"]);
        check!(change.kept == 2);
        check!(change.becomes_current);
        check!(change.drops_too_many());
    }

    #[test]
    fn an_older_roster_is_compared_with_the_one_before_it_and_fills_in_history() {
        let change = Change::of(
            &history(),
            day(2026, 1, 15),
            &set(&["a@x.org", "b@x.org", "c@x.org", "d@x.org"]),
        );

        check!(change.follows == Some(day(2025, 12, 1)));
        check!(change.added.is_empty());
        check!(change.dropped.is_empty());
        check!(!change.becomes_current);
        check!(!change.drops_too_many());
    }

    #[test]
    fn the_earliest_roster_follows_none() {
        let change = Change::of(&history(), day(2025, 1, 1), &set(&["a@x.org"]));

        check!(change.follows.is_none());
        check!(change.added == vec!["a@x.org"]);
        check!(!change.becomes_current);
    }

    #[test]
    fn a_roster_dated_the_same_day_as_the_current_one_replaces_it() {
        let change = Change::of(&history(), day(2026, 6, 1), &set(&["a@x.org"]));

        check!(change.follows == Some(day(2026, 6, 1)));
        check!(change.becomes_current);
    }

    #[test]
    fn the_first_roster_of_all_becomes_current() {
        let change = Change::of(&History::default(), day(2025, 12, 1), &set(&["a@x.org"]));

        check!(change.becomes_current);
        check!(!change.drops_too_many());
    }
}
