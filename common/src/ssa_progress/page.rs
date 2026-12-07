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
use super::report::{History, Milestone, Progress};
use super::upload;

const PAGE: &str = include_str!("page.html");

/// Where both sites serve the page.
pub const URL: &str = "/ssa-progress";

/// Where both sites serve the page's CSV.
pub const CSV_URL: &str = "/ssa-progress.csv";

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
    pub may_upload: bool,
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

    let chart = chart_section(
        view.range,
        view.generated,
        "ssa-progress",
        &chart::render(&view.history.month_ends(&view.range.months())),
        "Each point is the count at the end of its month; hover over one for its value.",
    );

    let roster_link = if view.may_upload {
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
        .replace("{{chart}}", chart.trim_end())
        .replace("{{definitions}}", definitions.trim_end())
        .replace("{{generated}}", &escape(view.generated))
        // Last, so that nothing in the roster's addresses is read as a
        // placeholder.
        .replace("{{rows}}", rows.trim_end())
}

#[cfg(test)]
mod tests {
    use super::super::super::report_kit::month::Month;
    use super::super::report::{Reached, Roster};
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
                    Reached::of_account(
                        day(2025, 1, 1),
                        &[(Milestone::FoundationsTraining, Some(day(2025, 2, 1)))],
                    ),
                ),
                (
                    String::from("b<x>@example.org"),
                    Reached::of_account(day(2025, 1, 1), &[]),
                ),
            ],
        )
    }

    fn view(history: &History, may_upload: bool) -> String {
        render(&View {
            history,
            as_of: day(2026, 12, 1),
            range: Range {
                first: Month::new(2026, 10).unwrap(),
                last: Month::new(2026, 11).unwrap(),
            },
            today: day(2026, 12, 7),
            generated: "7 Dec 2026, 18:00 UTC",
            may_upload,
        })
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
        assert!(!html.contains("{{"));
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
