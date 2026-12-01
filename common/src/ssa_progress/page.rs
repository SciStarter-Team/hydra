//! The Solar System Ambassadors progress page.
//!
//! **Shared file.** Byte-identical in orrery
//! (`src/staff/ssa_progress/page.rs`) and hydra
//! (`common/src/ssa_progress/page.rs`); see `report.rs`. The stylesheet is
//! the report kit's.

use std::fmt::Write;

use super::super::report_kit::format::{escape, thousands};
use super::super::report_kit::shell::STYLE;
use super::report::{Milestone, Progress};

const PAGE: &str = include_str!("page.html");

/// Where both sites serve the page.
pub const URL: &str = "/ssa-progress";

/// Where both sites serve the page's CSV.
pub const CSV_URL: &str = "/ssa-progress.csv";

/// The CSV's file name.
pub const CSV_FILENAME: &str = "solar-system-ambassadors.csv";

/// The page, showing `progress` as of `generated`.
pub fn render(progress: &Progress, generated: &str) -> String {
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

    PAGE.replace("{{style}}", STYLE)
        .replace("{{generated}}", &escape(generated))
        .replace("{{csv_url}}", CSV_URL)
        .replace("{{roster_size}}", &thousands(progress.roster_size as i64))
        .replace("{{rows}}", rows.trim_end())
        .replace("{{definitions}}", definitions.trim_end())
}

#[cfg(test)]
mod tests {
    use super::super::report::Milestones;
    use super::*;

    #[test]
    fn the_page_shows_each_milestone_with_its_count_and_addresses() {
        let progress = Progress::collect(
            1234,
            [
                (
                    String::from("a@example.org"),
                    Milestones::of_account(&[(Milestone::FoundationsTraining, true)]),
                ),
                (
                    String::from("b<x>@example.org"),
                    Milestones::of_account(&[]),
                ),
            ],
        );
        let html = render(&progress, "1 Dec 2026, 18:00 UTC");

        assert!(html.contains("1,234 addresses on the roster"));
        assert!(html.contains("As of 1 Dec 2026, 18:00 UTC"));
        assert!(html.contains(r#"<a href="/ssa-progress.csv">Download CSV</a>"#));
        assert!(html.contains(r#"<th scope="row">SSAs with SciStarter accounts</th>"#));
        assert!(html.contains("Show 2 addresses"));
        assert!(html.contains("a@example.org\nb&lt;x&gt;@example.org"));
        assert!(html.contains("Show 1 address</summary>"));
        assert!(html.contains("<dt>SSAs completed Ambassador process</dt>"));
        assert!(!html.contains("{{"));
    }
}
