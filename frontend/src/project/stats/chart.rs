//! The Stats tab's day-by-day charts, as orrery draws them: one panel per
//! measure, over the same days, each on its own scale, since page views and
//! clicks through differ by orders of magnitude and a shared axis flattens
//! the smaller ones to nothing. Each is an SVG, drawn here, a column per
//! day, every column titled with its day and count.

use jiff::civil::Date;

/// A measure, day by day.
pub struct Series<'a> {
    /// What it counts, singular and plural: "view", "views".
    pub one: &'a str,
    pub many: &'a str,

    /// Its class, which colors it.
    pub class: &'a str,
    pub values: &'a [i64],
}

const WIDTH: f64 = 720.0;
const HEIGHT: f64 = 120.0;
const LEFT: f64 = 48.0;
const RIGHT: f64 = 8.0;
const TOP: f64 = 8.0;
const BOTTOM: f64 = 24.0;

/// The smallest round number a column of `max` fits under: 1, 2 or 5
/// times a power of ten.
fn ceiling(max: i64) -> i64 {
    if max <= 0 {
        return 1;
    }
    let mut step = 1;
    loop {
        for multiple in [1, 2, 5] {
            if step * multiple >= max {
                return step * multiple;
            }
        }
        step *= 10;
    }
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn day_label(day: Date) -> String {
    day.strftime("%b %-d").to_string()
}

/// `series`, one panel, over `days`.
pub fn panel(days: &[Date], series: &Series) -> String {
    let top = ceiling(series.values.iter().copied().max().unwrap_or(0));
    let plot_width = WIDTH - LEFT - RIGHT;
    let plot_height = HEIGHT - TOP - BOTTOM;
    let slot = plot_width / days.len().max(1) as f64;
    let column = (slot * 0.7).clamp(1.0, 18.0);
    let total: i64 = series.values.iter().sum();

    let mut svg = format!(
        r#"<svg class="stats-chart" viewBox="0 0 {WIDTH} {HEIGHT}" role="img" aria-label="{}: {} over {} days">"#,
        escaped(series.many),
        total,
        days.len()
    );
    let base = TOP + plot_height;
    for (value, y) in [(0, base), (top, TOP)] {
        svg.push_str(&format!(
            r#"<line class="stats-grid" x1="{LEFT}" x2="{}" y1="{y}" y2="{y}"/><text class="stats-axis" x="{}" y="{}" text-anchor="end">{value}</text>"#,
            WIDTH - RIGHT,
            LEFT - 6.0,
            y + 4.0
        ));
    }
    for (i, (day, value)) in days.iter().zip(series.values).enumerate() {
        let height = plot_height * (*value as f64) / (top as f64);
        let x = LEFT + slot * i as f64 + (slot - column) / 2.0;
        let noun = if *value == 1 { series.one } else { series.many };
        svg.push_str(&format!(
            r#"<rect class="{}" x="{x:.1}" y="{:.1}" width="{column:.1}" height="{height:.1}"><title>{}: {value} {}</title></rect>"#,
            escaped(series.class),
            base - height,
            day_label(*day),
            escaped(noun)
        ));
    }
    let labelled = [0, days.len() / 2, days.len().saturating_sub(1)];
    for (n, i) in labelled.iter().enumerate() {
        if n > 0 && labelled[n - 1] == *i {
            continue;
        }
        let Some(day) = days.get(*i) else {
            continue;
        };
        let anchor = match n {
            0 => "start",
            1 => "middle",
            _ => "end",
        };
        let x = match n {
            0 => LEFT,
            1 => LEFT + slot * (*i as f64 + 0.5),
            _ => WIDTH - RIGHT,
        };
        svg.push_str(&format!(
            r#"<text class="stats-axis" x="{x:.1}" y="{}" text-anchor="{anchor}">{}</text>"#,
            HEIGHT - 6.0,
            day_label(*day)
        ));
    }
    svg.push_str("</svg>");
    svg
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;

    #[test]
    fn the_scale_tops_out_at_a_round_number() {
        check!(ceiling(0) == 1);
        check!(ceiling(1) == 1);
        check!(ceiling(3) == 5);
        check!(ceiling(17) == 20);
        check!(ceiling(51) == 100);
        check!(ceiling(2000) == 2000);
    }

    #[test]
    fn each_day_is_a_titled_column() {
        let days: Vec<Date> = (1..=3).map(|d| Date::constant(2026, 11, d)).collect();
        let svg = panel(
            &days,
            &Series {
                one: "view",
                many: "views",
                class: "stats-views",
                values: &[1, 0, 4],
            },
        );
        check!(svg.matches("<rect").count() == 3);
        check!(svg.contains("<title>Nov 1: 1 view</title>"));
        check!(svg.contains("<title>Nov 3: 4 views</title>"));
        check!(svg.contains(r#"aria-label="views: 5 over 3 days""#));
        check!(svg.contains(">Nov 2</text>"));
    }
}
