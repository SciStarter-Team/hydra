//! Loading a new roster: the form staff upload NASA's file through, the
//! preview of what it would change, and reading back what they confirm.
//!
//! Each site's adapter reads the form's fields, keeps the rosters, and
//! decides who may load one ([`super::report::may_upload`]).
//!
//! **Shared file.** Byte-identical in orrery and hydra; see `report.rs`.

use std::collections::BTreeSet;
use std::fmt::Write;

use super::super::report_kit::day::Day;
use super::super::report_kit::format::{escape, thousands};
use super::super::report_kit::shell::STYLE;
use super::super::report_kit::upload::addresses_in;
use super::page;
use super::report::{History, normalize};
use super::roster::{Change, RosterFile};

const PAGE: &str = include_str!("upload.html");

/// Where both sites serve the upload form, and take a confirmed roster.
pub const URL: &str = "/ssa-progress/roster";

/// Where the form sends the file, for the preview.
pub const PREVIEW_URL: &str = "/ssa-progress/roster/preview";

/// What a roster is called when its addresses were pasted in.
const PASTED: &str = "pasted text";

/// A roster already loaded, as the form page lists it.
pub struct Loaded {
    pub as_of: Day,
    pub size: usize,
    pub uploaded: Day,
    /// Who loaded it, if anyone is recorded.
    pub by: Option<String>,
    /// The file it was read from.
    pub source: String,
}

/// What the upload form sent, as the adapter read it from the request.
#[derive(Debug, Default)]
pub struct Submission {
    /// The roster's date, as the date input wrote it.
    pub as_of: String,
    /// The uploaded file's name and contents; empty if none was chosen.
    pub filename: String,
    pub bytes: Vec<u8>,
    /// Addresses pasted in instead of a file.
    pub pasted: String,
}

/// A roster read from a submission, waiting for staff to confirm it.
#[derive(Debug)]
pub struct Candidate {
    pub as_of: Day,
    /// The file it was read from.
    pub source: String,
    pub file: RosterFile,
}

impl Submission {
    /// The roster the form sent, or a message for staff saying what is
    /// wrong with it.
    pub fn read(&self, today: Day) -> Result<Candidate, String> {
        let as_of = roster_day(&self.as_of, today)?;
        let pasted = self.pasted.trim();

        let file = match (self.bytes.is_empty(), pasted.is_empty()) {
            (false, false) => {
                return Err(String::from(
                    "Choose a file or paste the addresses, not both.",
                ));
            }
            (true, true) => {
                return Err(String::from(
                    "Choose NASA's file, or paste the addresses from it.",
                ));
            }
            (false, true) => RosterFile::read(&self.filename, &self.bytes)?,
            (true, false) => RosterFile::read(PASTED, pasted.as_bytes())?,
        };

        Ok(Candidate {
            as_of,
            source: if self.bytes.is_empty() {
                String::from(PASTED)
            } else {
                self.filename.clone()
            },
            file,
        })
    }
}

/// A roster staff have confirmed, read back from the preview's form.
#[derive(Debug, PartialEq, Eq)]
pub struct Confirmed {
    pub as_of: Day,
    pub source: String,
    pub addresses: BTreeSet<String>,
}

impl Confirmed {
    /// Reads the preview form's fields: `as_of`, `source`, and `addresses`,
    /// one to a line. Every address is checked again, since the form came
    /// back from the browser.
    pub fn read(
        as_of: &str,
        source: &str,
        addresses: &str,
        today: Day,
    ) -> Result<Confirmed, String> {
        let as_of = roster_day(as_of, today)?;
        let addresses: BTreeSet<String> = addresses
            .lines()
            .flat_map(addresses_in)
            .map(|address| normalize(&address))
            .collect();

        if addresses.is_empty() {
            return Err(String::from(
                "The roster arrived with no addresses. Please load the file again.",
            ));
        }

        Ok(Confirmed {
            as_of,
            source: source.trim().to_owned(),
            addresses,
        })
    }
}

/// The roster's date, which must be a real day no later than `today`.
fn roster_day(text: &str, today: Day) -> Result<Day, String> {
    let day =
        Day::parse(text).ok_or_else(|| String::from("Give the date NASA's roster describes."))?;

    if day > today {
        return Err(String::from("A roster can't be dated after today."));
    }

    Ok(day)
}

fn document(title: &str, content: &str) -> String {
    PAGE.replace("{{style}}", STYLE)
        .replace("{{title}}", &escape(title))
        .replace("{{report_url}}", page::URL)
        // Last, so that nothing in the roster's addresses is read as a
        // placeholder.
        .replace("{{content}}", content)
}

/// The upload form, over the rosters already loaded. `notice` reports a
/// roster just loaded; `problem`, why the last submission was refused.
pub fn form(loaded: &[Loaded], today: Day, notice: Option<&str>, problem: Option<&str>) -> String {
    let mut content = String::new();

    if let Some(notice) = notice {
        let _ = write!(
            content,
            r#"      <p class="notice" role="status">{}</p>"#,
            escape(notice)
        );
    }

    if let Some(problem) = problem {
        let _ = write!(
            content,
            r#"      <p class="problem" role="alert">{}</p>"#,
            escape(problem)
        );
    }

    let _ = write!(
        content,
        r#"
      <section>
        <h2>Load a roster</h2>
        <form class="card form" method="post" action="{PREVIEW_URL}" enctype="multipart/form-data">
          <label>The date NASA&rsquo;s roster describes
            <input type="date" name="as_of" value="{today}" max="{today}" required>
          </label>
          <label>NASA&rsquo;s file
            <span class="hint">Excel, OpenDocument or CSV. Addresses are read from every cell of every sheet, so the file needs no particular columns.</span>
            <input type="file" name="roster" accept=".xlsx,.xls,.ods,.csv,.txt,text/csv,text/plain,application/vnd.openxmlformats-officedocument.spreadsheetml.sheet,application/vnd.ms-excel,application/vnd.oasis.opendocument.spreadsheet">
          </label>
          <label>Or paste the addresses
            <span class="hint">In place of a file: any text holding them, one to a line or not.</span>
            <textarea name="pasted" rows="6"></textarea>
          </label>
          <div class="actions">
            <button type="submit">Check this roster</button>
          </div>
        </form>
        <p class="prose">Nothing changes until you have checked what the roster would change and confirmed it.</p>
      </section>
"#
    );

    let _ = write!(
        content,
        r#"
      <section>
        <h2>Rosters loaded <span class="note">newest first</span></h2>
"#
    );

    if loaded.is_empty() {
        content.push_str("        <p class=\"prose\">None yet.</p>\n");
    } else {
        content.push_str(
            r#"        <div class="table-scroll">
          <table>
            <thead>
              <tr>
                <th scope="col">As of</th>
                <th scope="col" class="num">Ambassadors</th>
                <th scope="col">Loaded</th>
                <th scope="col">From</th>
              </tr>
            </thead>
            <tbody>
"#,
        );

        let mut newest_first: Vec<&Loaded> = loaded.iter().collect();
        newest_first.sort_by_key(|roster| std::cmp::Reverse(roster.as_of));

        for roster in newest_first {
            let by = roster
                .by
                .as_deref()
                .map(|by| format!(" by {}", escape(by)))
                .unwrap_or_default();

            let _ = write!(
                content,
                r#"              <tr>
                <th scope="row">{as_of}</th>
                <td class="num">{size}</td>
                <td>{uploaded}{by}</td>
                <td>{source}</td>
              </tr>
"#,
                as_of = roster.as_of.label(),
                size = thousands(roster.size as i64),
                uploaded = roster.uploaded.label(),
                source = escape(&roster.source),
            );
        }

        content.push_str(
            r#"            </tbody>
          </table>
        </div>
"#,
        );
    }

    content.push_str("      </section>");

    document("Load a new roster", &content)
}

/// What loading `candidate` would change, with the form that loads it.
pub fn preview(history: &History, candidate: &Candidate) -> String {
    let change = Change::of(history, candidate.as_of, &candidate.file.addresses);
    let count = candidate.file.addresses.len();
    let mut content = String::new();

    if change.drops_too_many() {
        let _ = write!(
            content,
            r#"      <p class="warning" role="alert">{} of the {} addresses on the roster as of {} are missing from this one. Each roster replaces the one before it, so check that this is NASA&rsquo;s complete list before loading it.</p>
"#,
            thousands(change.dropped.len() as i64),
            thousands((change.kept + change.dropped.len()) as i64),
            change.follows.map(Day::label).unwrap_or_default(),
        );
    }

    let _ = write!(
        content,
        r#"      <section>
        <h2>Check the roster <span class="note">nothing has changed yet</span></h2>
        <ul class="summary">
          <li>{count} {noun} read from {source}, as NASA&rsquo;s roster on {as_of}.</li>
"#,
        count = thousands(count as i64),
        noun = if count == 1 { "address" } else { "addresses" },
        source = escape(&candidate.source),
        as_of = candidate.as_of.label(),
    );

    if candidate.file.sheets.len() > 1 {
        let sheets: Vec<String> = candidate
            .file
            .sheets
            .iter()
            .map(|(name, found)| format!("{} ({})", escape(name), thousands(*found as i64)))
            .collect();
        let _ = writeln!(
            content,
            "          <li>Read from every sheet: {}. If a sheet should not count, remove it from the file and load it again.</li>",
            sheets.join(", ")
        );
    }

    match change.follows {
        Some(follows) => {
            let _ = writeln!(
                content,
                "          <li>Against the roster as of {}: {} new, {} no longer listed, {} on both.</li>",
                follows.label(),
                thousands(change.added.len() as i64),
                thousands(change.dropped.len() as i64),
                thousands(change.kept as i64),
            );
        }
        None => content.push_str("          <li>It will be the earliest roster.</li>\n"),
    }

    if change.becomes_current {
        content.push_str("          <li>It will become the current roster.</li>\n");
    } else if let Some(current) = history.current() {
        let _ = writeln!(
            content,
            "          <li>The roster as of {} stays current; this one fills in the report&rsquo;s history from {}.</li>",
            current.as_of.label(),
            candidate.as_of.label(),
        );
    }

    content.push_str("        </ul>\n        <div class=\"lists\">\n");

    for (label, addresses) in [
        ("New", &change.added),
        ("No longer listed", &change.dropped),
    ] {
        if !addresses.is_empty() {
            let _ = writeln!(
                content,
                "          <details><summary>{label}: {}</summary><pre>{}</pre></details>",
                thousands(addresses.len() as i64),
                escape(&addresses.join("\n")),
            );
        }
    }

    let all: Vec<&str> = candidate
        .file
        .addresses
        .iter()
        .map(String::as_str)
        .collect();

    let _ = write!(
        content,
        r#"        </div>
        <form method="post" action="{URL}">
          <input type="hidden" name="as_of" value="{as_of}">
          <input type="hidden" name="source" value="{source}">
          <input type="hidden" name="addresses" value="{addresses}">
          <div class="actions">
            <button type="submit">Load this roster</button>
            <a href="{URL}">Start again</a>
          </div>
        </form>
      </section>"#,
        as_of = candidate.as_of,
        source = escape(&candidate.source),
        addresses = escape(&all.join("\n")),
    );

    document("Check the new roster", &content)
}

/// What the form page says once a roster is loaded.
pub fn loaded_notice(as_of: Day, size: usize) -> String {
    format!(
        "Loaded the roster as of {}: {} Solar System Ambassadors.",
        as_of.label(),
        thousands(size as i64)
    )
}

#[cfg(test)]
mod tests {
    use super::super::report::Roster;
    use super::*;
    use assert2::check;

    fn day(year: i32, month: u32, d: u32) -> Day {
        Day::new(year, month, d).unwrap()
    }

    fn today() -> Day {
        day(2026, 12, 7)
    }

    fn submission(as_of: &str, file: &[u8], pasted: &str) -> Submission {
        Submission {
            as_of: as_of.to_owned(),
            filename: if file.is_empty() {
                String::new()
            } else {
                String::from("roster.csv")
            },
            bytes: file.to_vec(),
            pasted: pasted.to_owned(),
        }
    }

    fn history() -> History {
        History::new(
            [Roster::new(
                day(2025, 12, 1),
                ["a@x.org", "b@x.org", "c@x.org"].map(String::from),
            )],
            [],
        )
    }

    #[test]
    fn a_file_or_pasted_text_is_read_but_not_both_or_neither() {
        let file = submission("2026-12-01", b"Email\nA@x.org\n", "")
            .read(today())
            .unwrap();
        check!(file.source == "roster.csv");
        check!(file.as_of == day(2026, 12, 1));
        check!(file.file.addresses.contains("a@x.org"));

        let pasted = submission("2026-12-01", b"", " a@x.org\n")
            .read(today())
            .unwrap();
        check!(pasted.source == "pasted text");

        check!(
            submission("2026-12-01", b"a@x.org", "b@x.org")
                .read(today())
                .is_err()
        );
        check!(submission("2026-12-01", b"", "  ").read(today()).is_err());
    }

    #[test]
    fn a_roster_needs_a_date_no_later_than_today() {
        check!(
            submission("", b"", "a@x.org").read(today()).unwrap_err()
                == "Give the date NASA's roster describes."
        );
        check!(
            submission("2026-12-08", b"", "a@x.org")
                .read(today())
                .unwrap_err()
                == "A roster can't be dated after today."
        );
    }

    #[test]
    fn the_preview_says_what_would_change_and_carries_the_roster_to_confirm() {
        let candidate = submission("2026-12-01", b"", "a@x.org\nd@x.org")
            .read(today())
            .unwrap();
        let html = preview(&history(), &candidate);

        check!(
            html.contains(
                "2 addresses read from pasted text, as NASA&rsquo;s roster on 1 Dec 2026."
            )
        );
        check!(html.contains(
            "Against the roster as of 1 Dec 2025: 1 new, 2 no longer listed, 1 on both."
        ));
        check!(html.contains("It will become the current roster."));
        check!(html.contains("<summary>New: 1</summary><pre>d@x.org</pre>"));
        check!(html.contains("<summary>No longer listed: 2</summary><pre>b@x.org\nc@x.org</pre>"));
        check!(html.contains("are missing from this one"));
        check!(html.contains(r#"<input type="hidden" name="as_of" value="2026-12-01">"#));
        check!(html.contains("name=\"addresses\" value=\"a@x.org\nd@x.org\""));
        check!(!html.contains("{{"));
    }

    #[test]
    fn an_older_roster_is_said_to_fill_in_history() {
        let candidate = submission("2025-06-01", b"", "a@x.org")
            .read(today())
            .unwrap();
        let html = preview(&history(), &candidate);

        check!(html.contains("It will be the earliest roster."));
        check!(html.contains("The roster as of 1 Dec 2025 stays current; this one fills in the report&rsquo;s history from 1 Jun 2025."));
    }

    #[test]
    fn a_confirmed_roster_is_checked_again() {
        let confirmed = Confirmed::read(
            "2026-12-01",
            " roster.xlsx ",
            "A@x.org\nnonsense\nb@x.org\n",
            today(),
        )
        .unwrap();

        check!(
            confirmed
                == Confirmed {
                    as_of: day(2026, 12, 1),
                    source: String::from("roster.xlsx"),
                    addresses: ["a@x.org", "b@x.org"]
                        .map(String::from)
                        .into_iter()
                        .collect(),
                }
        );
        check!(Confirmed::read("2026-12-01", "", "nonsense", today()).is_err());
        check!(Confirmed::read("2027-01-01", "", "a@x.org", today()).is_err());
    }

    #[test]
    fn the_form_lists_the_rosters_newest_first() {
        let html = form(
            &[
                Loaded {
                    as_of: day(2025, 12, 1),
                    size: 1234,
                    uploaded: day(2025, 12, 1),
                    by: None,
                    source: String::from("The roster loaded when the table was made"),
                },
                Loaded {
                    as_of: day(2026, 12, 1),
                    size: 1250,
                    uploaded: day(2026, 12, 7),
                    by: Some(String::from("hannah@example.org")),
                    source: String::from("roster.xlsx"),
                },
            ],
            today(),
            Some("Loaded."),
            None,
        );

        let newer = html.find("1 Dec 2026").unwrap();
        let older = html.find("1 Dec 2025").unwrap();
        check!(newer < older);
        check!(html.contains("7 Dec 2026 by hannah@example.org"));
        check!(html.contains(r#"<p class="notice" role="status">Loaded.</p>"#));
        check!(html.contains(r#"max="2026-12-07""#));
        check!(!html.contains("{{"));
    }
}
