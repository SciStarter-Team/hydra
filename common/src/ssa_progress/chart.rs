//! The Solar System Ambassadors chart: the roster and each milestone, month
//! by month, as they stood at each month's end.
//!
//! **Shared file.** Byte-identical in orrery and hydra; see `report.rs`. The
//! drawing is the report kit's (`report_kit/svg.rs`).
//!
//! Every series gets a line panel of its own. They are all counts of people,
//! but of very different sizes — the roster runs to four figures, the
//! Ambassadors to one — so on a shared scale the smaller lines would lie flat
//! along the baseline and their changes would be invisible.

use super::super::report_kit::month::Month;
use super::super::report_kit::svg::{self, Frame};
use super::report::{Milestone, MonthEnd};

const TITLE_ID: &str = "ssa-progress-title";
const FIRST_TOP: f64 = 124.0;
const PANEL_H: f64 = 80.0;
/// From one panel's top to the next: the panel, room for the next panel's
/// heading, and headroom for the labels over its line.
const PANEL_STEP: f64 = PANEL_H + 60.0;

/// What the roster's panel is called.
pub const ROSTER_LABEL: &str = "NASA Solar System Ambassadors on the roster";

/// Renders the chart for `months`, which must be in order and contiguous.
pub fn render(months: &[MonthEnd]) -> String {
    let frame = Frame::new(months.len());

    let range = match (months.first(), months.last()) {
        (Some(first), Some(last)) if first.month == last.month => first.month.long_label(),
        (Some(first), Some(last)) => {
            format!("{} – {}", first.month.long_label(), last.month.long_label())
        }
        _ => String::from("no months"),
    };

    let panels: Vec<(&str, Vec<i64>)> = std::iter::once((
        ROSTER_LABEL,
        months.iter().map(|m| m.roster_size as i64).collect(),
    ))
    .chain(Milestone::ALL.iter().map(|&milestone| {
        (
            milestone.label(),
            months.iter().map(|m| m.count(milestone) as i64).collect(),
        )
    }))
    .collect();

    let axis_top = FIRST_TOP + PANEL_STEP * (panels.len() - 1) as f64 + PANEL_H + 16.0;
    let foot_top = axis_top + 48.0;
    let height = foot_top + 30.0;

    let mut out = String::new();
    svg::open(&mut out, frame.width, height, TITLE_ID);
    svg::title(
        &mut out,
        TITLE_ID,
        "Solar System Ambassadors on SciStarter",
        &[
            format!("How far they had got by the end of each month, {range}."),
            String::from("Each person is counted once, under the address on NASA's roster."),
        ],
    );

    let month_list: Vec<Month> = months.iter().map(|m| m.month).collect();

    for (i, (label, values)) in panels.iter().enumerate() {
        let top = FIRST_TOP + PANEL_STEP * i as f64;

        svg::panel_heading(&mut out, label, top, 18.0);
        svg::line_panel(&mut out, &frame, &month_list, values, top, PANEL_H, label);
    }

    for (i, m) in months.iter().enumerate() {
        svg::month_label(&mut out, &frame, i, m.month, axis_top);
    }

    svg::foot(
        &mut out,
        &[
            String::from(
                "Each month counts the people on the roster in force at its end: the newest NASA had sent by then.",
            ),
            String::from("Months before the first roster are counted with the first roster."),
        ],
        foot_top,
    );

    svg::close(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn month_end(month: u32, roster_size: usize, counts: [usize; 5]) -> MonthEnd {
        MonthEnd {
            month: Month::new(2026, month).unwrap(),
            roster_size,
            counts,
        }
    }

    #[test]
    fn every_series_has_a_panel_and_says_what_it_is_on_hover() {
        let svg = render(&[
            month_end(5, 1_234, [130, 40, 23, 16, 5]),
            month_end(6, 1_250, [134, 42, 25, 18, 6]),
        ]);

        assert!(svg.contains(&format!(">{ROSTER_LABEL}<")));
        for milestone in Milestone::ALL {
            assert!(svg.contains(&format!(">{}<", milestone.label())));
        }
        assert!(svg.contains(&format!("<title>Jun 2026: 1,250 {ROSTER_LABEL}</title>")));
        assert!(svg.contains("<title>Jun 2026: 6 SSAs completed Ambassador process</title>"));
        assert!(svg.contains("May 2026 – June 2026"));
    }
}
