//! The Solar System Ambassadors progress page.
//!
//! **Shared file.** Byte-identical in orrery
//! (`src/staff/ssa_progress/page.rs`) and hydra
//! (`common/src/ssa_progress/page.rs`); see `report.rs`. The stylesheet is
//! the report kit's.

use std::fmt::Write;

use super::super::report_kit::day::Day;
use super::super::report_kit::format::{escape, thousands};
use super::super::report_kit::month::{DefaultSpan, Range};
use super::super::report_kit::shell::{DOWNLOAD_PNG, STYLE, chart_section};
use super::chart;
use super::report::{DNSL_DEFINITION, History, Milestone, PARTICIPATION_DEFINITION, Progress};
use super::upload;

const PAGE: &str = include_str!("page.html");

/// Where both sites serve the page.
pub const URL: &str = "/ssa-progress";

/// Where both sites serve the page's CSV.
pub const CSV_URL: &str = "/ssa-progress.csv";

/// Where staff ask for an import from Zoom, on a site that imports.
pub const ZOOM_IMPORT_URL: &str = "/ssa-progress/zoom";

/// The CSV's file name, as of `day`.
pub fn csv_filename(day: Day) -> String {
    format!("solar-system-ambassadors-{day}.csv")
}

/// How far back the chart reaches when no range is asked for.
pub const DEFAULT_SPAN: DefaultSpan = DefaultSpan::Trailing(24);

/// The day the page and CSV are asked about: `?as_of=YYYY-MM-DD`, or
/// `today` when it is missing, unreadable, or still to come.
pub fn as_of(requested: Option<&str>, today: Day) -> Day {
    requested
        .and_then(Day::parse)
        .filter(|day| *day <= today)
        .unwrap_or(today)
}

/// What the page shows.
pub struct View<'a> {
    pub history: &'a History,
    /// The day the table answers for.
    pub as_of: Day,
    /// The months the chart covers.
    pub range: Range,
    pub today: Day,
    /// When the figures were read, for the page to say.
    pub generated: &'a str,
    /// Whether the reader may load a new roster, and so is offered the link.
    pub may_manage: bool,
    /// When the Zoom data was last imported, as the page says it; `None`
    /// when it never has been.
    pub zoom_imported: Option<&'a str>,
    /// Whether the reader is offered the button that imports from Zoom, at
    /// [`ZOOM_IMPORT_URL`].
    pub may_import: bool,
}

/// The note beside the table's heading: the roster's size and date.
pub fn roster_note(progress: &Progress) -> String {
    match progress.roster_as_of {
        Some(as_of) => format!(
            "{} NASA Solar System Ambassadors as of {}",
            thousands(progress.roster_size as i64),
            as_of.label()
        ),
        None => String::from("No roster has been loaded"),
    }
}

/// The heading for affiliate project participation, and the note beside it.
const PARTICIPATION_HEADING: &str = "Affiliate project participation";

/// `count` and its noun, singular or plural, the count in thousands.
fn counted(count: u64, one: &str, many: &str) -> String {
    format!(
        "{} {}",
        thousands(count as i64),
        if count == 1 { one } else { many }
    )
}

/// The note beside the participation heading.
pub fn participation_note(progress: &Progress) -> String {
    match progress.participation.total {
        0 => String::from("No contributions yet"),
        total => format!(
            "{} by {}",
            counted(total, "contribution", "contributions"),
            counted(progress.contributors().len() as u64, "SSA", "SSAs"),
        ),
    }
}

/// What the SSAs had contributed to affiliate projects: a row per project,
/// then everyone who had contributed, behind a disclosure.
fn participation(progress: &Progress) -> String {
    if progress.participation.projects.is_empty() {
        return String::from(
            r#"<p class="prose">No SSA had contributed to an affiliate project by this day.</p>"#,
        );
    }

    let mut projects = String::new();

    for total in &progress.participation.projects {
        let _ = write!(
            projects,
            r#"              <tr>
                <th scope="row"><a href="{path}">{name}</a></th>
                <td class="num">{people}</td>
                <td class="num">{contributions}</td>
              </tr>
"#,
            path = escape(&total.project.path),
            name = escape(&total.project.name),
            people = thousands(total.people as i64),
            contributions = thousands(total.contributions as i64),
        );
    }

    let contributors = progress.contributors();
    let mut people = String::new();

    for member in &contributors {
        let _ = write!(
            people,
            r#"                <tr>
                  <th scope="row">{address}</th>
                  <td class="num">{contributions}</td>
                </tr>
"#,
            address = escape(&member.address),
            contributions = thousands(member.contributions as i64),
        );
    }

    format!(
        r#"<div class="table-scroll">
          <table class="participation">
            <thead>
              <tr>
                <th scope="col">Project</th>
                <th scope="col" class="num">SSAs</th>
                <th scope="col" class="num">Contributions</th>
              </tr>
            </thead>
            <tbody>
{projects}            </tbody>
          </table>
        </div>
        <details class="by-ssa">
          <summary>Show each SSA&rsquo;s contributions ({count})</summary>
          <div class="table-scroll">
            <table class="participation">
              <thead>
                <tr>
                  <th scope="col">Roster address</th>
                  <th scope="col" class="num">Contributions</th>
                </tr>
              </thead>
              <tbody>
{people}              </tbody>
            </table>
          </div>
        </details>"#,
        count = thousands(contributors.len() as i64),
    )
}

/// The heading for DNSL registrations and attendance.
const DNSL_HEADING: &str = "DNSL registrations and attendance";

/// The note beside the DNSL heading.
pub fn dnsl_note(progress: &Progress) -> String {
    match progress.dnsl.registered() {
        0 if progress.dnsl.attended() == 0 => String::from("No SSA has registered yet"),
        registered => format!(
            "{} registered, {} attended",
            counted(registered as u64, "SSA", "SSAs"),
            thousands(progress.dnsl.attended() as i64),
        ),
    }
}

/// Where the Zoom data came from and when, and for staff, the button that
/// imports it again.
fn zoom_import(view: &View<'_>) -> String {
    let read = match view.zoom_imported {
        Some(when) => format!("Imported from Zoom {}.", escape(when)),
        None => String::from("Nothing has been imported from Zoom yet."),
    };

    if !view.may_import {
        return format!(r#"<p class="prose">{read}</p>"#);
    }

    format!(
        r#"<form class="zoom-import" method="post" action="{ZOOM_IMPORT_URL}" data-zoom-import>
          <p class="prose">{read}</p>
          <button type="submit" class="download"><span class="spinner" aria-hidden="true"></span><span data-import-label>Import from Zoom</span></button>
          <p class="prose import-status"><span role="status" data-import-status></span> <span class="elapsed" aria-hidden="true" data-import-elapsed></span></p>
        </form>"#
    )
}

/// The SSAs' DNSL registrations and attendance: a row per DNSL, then
/// everyone who had registered or attended, behind a disclosure.
fn dnsl(progress: &Progress) -> String {
    let dnsl = &progress.dnsl;

    if dnsl.days.is_empty() && dnsl.people.is_empty() {
        return String::from(
            r#"<p class="prose">No one had registered for a DNSL by this day.</p>"#,
        );
    }

    let mut days = String::new();

    for row in &dnsl.days {
        let _ = write!(
            days,
            r#"              <tr>
                <th scope="row">{day}</th>
                <td class="num">{registered}</td>
                <td class="num">{attended}</td>
              </tr>
"#,
            day = escape(&row.day.label()),
            registered = thousands(row.registered as i64),
            attended = row
                .attended
                .map(|attended| thousands(attended as i64))
                .unwrap_or_else(|| String::from("Upcoming")),
        );
    }

    let table = format!(
        r#"<div class="table-scroll">
          <table class="participation">
            <thead>
              <tr>
                <th scope="col">DNSL</th>
                <th scope="col" class="num">SSAs registered</th>
                <th scope="col" class="num">SSAs attended</th>
              </tr>
            </thead>
            <tbody>
{days}            </tbody>
          </table>
        </div>"#
    );

    if dnsl.people.is_empty() {
        return table;
    }

    let mut people = String::new();

    for person in &dnsl.people {
        let _ = write!(
            people,
            r#"                <tr>
                  <th scope="row">{address}</th>
                  <td class="num">{registered}</td>
                  <td class="num">{attended}</td>
                </tr>
"#,
            address = escape(&person.address),
            registered = thousands(person.registered as i64),
            attended = thousands(person.attended as i64),
        );
    }

    format!(
        r#"{table}
        <details class="by-ssa">
          <summary>Show each SSA&rsquo;s DNSLs ({count})</summary>
          <div class="table-scroll">
            <table class="participation">
              <thead>
                <tr>
                  <th scope="col">Roster address</th>
                  <th scope="col" class="num">Registered</th>
                  <th scope="col" class="num">Attended</th>
                </tr>
              </thead>
              <tbody>
{people}              </tbody>
            </table>
          </div>
        </details>"#,
        count = thousands(dnsl.people.len() as i64),
    )
}

/// The page the import answers with: whether it worked, what it read, and
/// the way back to the report. The report's script shows `message` where
/// the button is; without the script, the reader sees this page.
pub fn import_outcome(imported: bool, message: &str) -> String {
    format!(
        r#"<!doctype html>
<html lang="en">
  <head>
    <meta charset="UTF-8">
    <meta name="viewport" content="width=device-width, initial-scale=1" />
    <meta name="robots" content="noindex">
    <title>Import from Zoom</title>
    <style>
{STYLE}
    </style>
  </head>
  <body>
    <div class="page">
      <header class="masthead">
        <div class="eyebrow">SciStarter &middot; Solar System Ambassadors</div>
        <h1>Import from Zoom</h1>
        <p class="standfirst" data-outcome="{outcome}">{message}</p>
        <p class="prose"><a href="{URL}#dnsl">Back to the report</a></p>
      </header>
    </div>
  </body>
</html>
"#,
        outcome = if imported { "imported" } else { "failed" },
        message = escape(message),
    )
}

/// The page.
pub fn render(view: &View<'_>) -> String {
    let progress = view.history.as_of(view.as_of);
    let mut rows = String::new();
    let mut definitions = String::new();

    for milestone in Milestone::ALL {
        let addresses: Vec<&str> = progress.addresses(milestone).collect();

        let list = if addresses.is_empty() {
            String::from("&mdash;")
        } else {
            format!(
                r#"<details>
                    <summary>Show {count} {noun}</summary>
                    <button type="button" class="download" data-copy>Copy addresses</button>
                    <pre id="{key}">{list}</pre>
                  </details>"#,
                count = thousands(addresses.len() as i64),
                noun = if addresses.len() == 1 {
                    "address"
                } else {
                    "addresses"
                },
                key = milestone.key(),
                list = escape(&addresses.join("\n")),
            )
        };

        let _ = write!(
            rows,
            r#"              <tr>
                <th scope="row">{label}</th>
                <td class="num">{count}</td>
                <td class="addresses">
                  {list}
                </td>
              </tr>
"#,
            label = escape(milestone.label()),
            count = thousands(addresses.len() as i64),
        );

        let _ = write!(
            definitions,
            r#"          <dt>{}</dt>
          <dd>{}</dd>
"#,
            escape(milestone.label()),
            escape(milestone.definition()),
        );
    }

    for (heading, definition) in [
        (DNSL_HEADING, DNSL_DEFINITION),
        (PARTICIPATION_HEADING, PARTICIPATION_DEFINITION),
    ] {
        let _ = write!(
            definitions,
            r#"          <dt>{}</dt>
          <dd>{}</dd>
"#,
            heading,
            escape(definition),
        );
    }

    let chart = chart_section(
        view.range,
        view.generated,
        "ssa-progress",
        &chart::render(&view.history.month_ends(&view.range.months())),
        "Each point is the count at the end of its month; hover over one for its value.",
    );

    let roster_link = if view.may_manage {
        format!(r#"<a href="{}">Load a new roster</a>"#, upload::URL)
    } else {
        String::new()
    };

    PAGE.replace("{{style}}", STYLE)
        .replace("{{download_png}}", DOWNLOAD_PNG)
        .replace("{{url}}", URL)
        .replace("{{as_of}}", &view.as_of.to_string())
        .replace("{{today}}", &view.today.to_string())
        .replace("{{from}}", &view.range.first.to_string())
        .replace("{{to}}", &view.range.last.to_string())
        .replace(
            "{{csv_url}}",
            &escape(&format!("{CSV_URL}?as_of={}", view.as_of)),
        )
        .replace("{{roster_link}}", &roster_link)
        .replace("{{as_of_label}}", &escape(&view.as_of.label()))
        .replace("{{roster_note}}", &escape(&roster_note(&progress)))
        .replace("{{dnsl_heading}}", DNSL_HEADING)
        .replace("{{dnsl_note}}", &escape(&dnsl_note(&progress)))
        .replace("{{zoom_import}}", &zoom_import(view))
        .replace("{{participation_heading}}", PARTICIPATION_HEADING)
        .replace(
            "{{participation_note}}",
            &escape(&participation_note(&progress)),
        )
        .replace("{{chart}}", chart.trim_end())
        .replace("{{definitions}}", definitions.trim_end())
        .replace("{{generated}}", &escape(view.generated))
        // Last, so that nothing in the roster's addresses or the projects'
        // names is read as a placeholder.
        .replace("{{dnsl}}", &dnsl(&progress))
        .replace("{{participation}}", &participation(&progress))
        .replace("{{rows}}", rows.trim_end())
}

#[cfg(test)]
mod tests {
    use super::super::super::report_kit::month::Month;
    use super::super::dnsl::{Attendee, Dnsl, Occurrence, Registrant, Session, Webinar};
    use super::super::report::{Account, Contribution, Project, Reached, Roster};
    use super::*;

    fn day(year: i32, month: u32, d: u32) -> Day {
        Day::new(year, month, d).unwrap()
    }

    fn history() -> History {
        History::new(
            [Roster::new(
                day(2025, 12, 1),
                (0..1234).map(|i| format!("ssa{i}@example.org")).chain([
                    String::from("a@example.org"),
                    String::from("b<x>@example.org"),
                ]),
            )],
            [
                (
                    String::from("a@example.org"),
                    Account {
                        key: String::from("1"),
                        addresses: vec![String::from("a.home@example.org")],
                        reached: Reached::of_account(
                            day(2025, 1, 1),
                            &[(Milestone::FoundationsTraining, Some(day(2025, 2, 1)))],
                        ),
                        contributions: vec![Contribution {
                            project: Project {
                                path: String::from("/rocks"),
                                name: String::from("Rocks & <Stones>"),
                            },
                            day: day(2025, 3, 1),
                            count: 1500,
                        }],
                    },
                ),
                (
                    String::from("b<x>@example.org"),
                    Account {
                        key: String::from("2"),
                        addresses: Vec::new(),
                        reached: Reached::of_account(day(2025, 1, 1), &[]),
                        contributions: Vec::new(),
                    },
                ),
            ],
        )
    }

    fn view(history: &History, may_manage: bool) -> String {
        render(&View {
            history,
            as_of: day(2026, 12, 1),
            range: Range {
                first: Month::new(2026, 10).unwrap(),
                last: Month::new(2026, 11).unwrap(),
            },
            today: day(2026, 12, 7),
            generated: "7 Dec 2026, 18:00 UTC",
            may_manage,
            zoom_imported: Some("6 Dec 2026, 09:30 UTC"),
            may_import: may_manage,
        })
    }

    /// The history, with a DNSL on 19 Nov 2026 that `a@example.org`
    /// registered for under their home address and attended, and one on
    /// 17 Dec still to come.
    fn with_dnsl(history: History) -> History {
        let registrant = |id: &str, email: &str| Registrant {
            id: id.to_string(),
            email: email.to_string(),
            registered: day(2026, 11, 1),
            occurrences: Vec::new(),
        };

        history.with_dnsl(Dnsl::new([
            Webinar {
                topic: String::from("Do NASA Science LIVE: Help Scientists"),
                occurrences: vec![Occurrence {
                    id: String::new(),
                    day: day(2026, 11, 19),
                }],
                registrants: vec![
                    registrant("r1", "a.home@example.org"),
                    registrant("r2", "someone@example.org"),
                ],
                sessions: vec![Session {
                    day: day(2026, 11, 19),
                    attendees: vec![Attendee {
                        registrant: String::from("r1"),
                        email: String::new(),
                        joined: day(2026, 11, 19),
                    }],
                }],
            },
            Webinar {
                topic: String::from("Do NASA Science LIVE! [December Save the Date]"),
                occurrences: vec![Occurrence {
                    id: String::new(),
                    day: day(2026, 12, 17),
                }],
                registrants: vec![registrant("r3", "someone@example.org")],
                sessions: Vec::new(),
            },
        ]))
    }

    #[test]
    fn the_page_shows_each_milestone_with_its_count_and_addresses() {
        let history = history();
        let html = view(&history, false);

        assert!(html.contains("Progress as of 1 Dec 2026"));
        assert!(html.contains("1,236 NASA Solar System Ambassadors as of 1 Dec 2025"));
        assert!(html.contains(r#"<a href="/ssa-progress.csv?as_of=2026-12-01">Download CSV</a>"#));
        assert!(html.contains(r#"name="as_of" value="2026-12-01" max="2026-12-07""#));
        assert!(html.contains(r#"name="from" value="2026-10""#));
        assert!(html.contains(r#"<th scope="row">SSAs with SciStarter accounts</th>"#));
        assert!(html.contains("Show 2 addresses"));
        assert!(html.contains("a@example.org\nb&lt;x&gt;@example.org"));
        assert!(html.contains("Show 1 address</summary>"));
        assert!(html.contains("<dt>SSAs completed Ambassador process</dt>"));
        assert!(html.contains(r#"id="report-chart""#));
        assert!(html.contains("data-download-png"));
        assert!(html.contains("Read 7 Dec 2026, 18:00 UTC."));
        assert!(!html.contains("Load a new roster"));
        assert!(!html.contains(r#"<form class="zoom-import""#));
        assert!(html.contains("Imported from Zoom 6 Dec 2026, 09:30 UTC."));
        assert!(!html.contains("{{"));
    }

    #[test]
    fn the_page_shows_contributions_by_project_and_by_ssa() {
        let history = history();
        let html = view(&history, false);

        assert!(html.contains("Affiliate project participation as of 1 Dec 2026"));
        assert!(html.contains("1,500 contributions by 1 SSA"));
        assert!(html.contains(r#"<a href="/rocks">Rocks &amp; &lt;Stones&gt;</a>"#));
        assert!(html.contains("Show each SSA&rsquo;s contributions (1)"));
        assert!(html.contains(r#"<th scope="row">a@example.org</th>"#));
        assert!(html.contains("<dt>Affiliate project participation</dt>"));
    }

    #[test]
    fn the_page_shows_dnsl_registrations_and_attendance() {
        let history = with_dnsl(history());
        let html = view(&history, false);

        assert!(html.contains("DNSL registrations and attendance as of 1 Dec 2026"));
        assert!(html.contains("1 SSA registered, 1 attended"));
        assert!(html.contains(
            "<th scope=\"row\">19 Nov 2026</th>\n                <td class=\"num\">1</td>\n                <td class=\"num\">1</td>"
        ));
        assert!(html.contains(
            "<th scope=\"row\">17 Dec 2026</th>\n                <td class=\"num\">0</td>\n                <td class=\"num\">Upcoming</td>"
        ));
        assert!(html.contains("Show each SSA&rsquo;s DNSLs (1)"));
        assert!(!html.contains("a.home@example.org"));
        assert!(html.contains("<dt>DNSL registrations and attendance</dt>"));
        assert!(html.find(r#"id="dnsl""#) < html.find("Affiliate project participation as of"));
    }

    #[test]
    fn with_nothing_from_zoom_the_page_says_so() {
        let history = history();
        let html = render(&View {
            history: &history,
            as_of: day(2026, 12, 1),
            range: Range {
                first: Month::new(2026, 10).unwrap(),
                last: Month::new(2026, 11).unwrap(),
            },
            today: day(2026, 12, 7),
            generated: "7 Dec 2026, 18:00 UTC",
            may_manage: false,
            zoom_imported: None,
            may_import: false,
        });

        assert!(html.contains("Nothing has been imported from Zoom yet."));
        assert!(html.contains("No one had registered for a DNSL by this day."));
        assert!(html.contains("No SSA has registered yet"));
    }

    #[test]
    fn staff_are_offered_the_import_from_zoom() {
        let history = history();
        let html = view(&history, true);

        assert!(html.contains(
            r#"<form class="zoom-import" method="post" action="/ssa-progress/zoom" data-zoom-import>"#
        ));
        assert!(html.contains("<span data-import-label>Import from Zoom</span></button>"));
        assert!(html.contains(r#"<span role="status" data-import-status></span>"#));
    }

    #[test]
    fn the_import_answers_with_its_outcome() {
        let html = import_outcome(false, "Zoom answered 401 <Unauthorized>.");

        assert!(
            html.contains(r#"data-outcome="failed">Zoom answered 401 &lt;Unauthorized&gt;.</p>"#)
        );
        assert!(html.contains(r##"<a href="/ssa-progress#dnsl">Back to the report</a>"##));
        assert!(import_outcome(true, "Imported.").contains(r#"data-outcome="imported""#));
    }

    #[test]
    fn with_no_contributions_the_page_says_so() {
        let history = History::new(
            [Roster::new(
                day(2025, 12, 1),
                [String::from("a@example.org")],
            )],
            [],
        );
        let html = view(&history, false);

        assert!(html.contains("No contributions yet"));
        assert!(html.contains("No SSA had contributed to an affiliate project by this day."));
        assert!(!html.contains(r#"<details class="by-ssa">"#));
    }

    #[test]
    fn staff_are_offered_the_roster_upload() {
        let history = history();

        assert!(
            view(&history, true)
                .contains(r#"<a href="/ssa-progress/roster">Load a new roster</a>"#)
        );
    }

    #[test]
    fn with_no_roster_the_page_says_so() {
        let history = History::default();

        assert!(view(&history, false).contains("No roster has been loaded"));
    }

    #[test]
    fn the_day_asked_for_is_read_and_kept_out_of_the_future() {
        let today = day(2026, 12, 7);

        assert_eq!(as_of(Some("2026-06-30"), today), day(2026, 6, 30));
        assert_eq!(as_of(Some("2027-01-01"), today), today);
        assert_eq!(as_of(Some("June"), today), today);
        assert_eq!(as_of(None, today), today);
    }
}
