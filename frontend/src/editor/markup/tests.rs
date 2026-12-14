use assert2::check;
use common::badge::Badge;

use super::*;

fn problems(html: &str) -> Vec<String> {
    check(html).problems
}

fn mentions(problems: &[String], text: &str) -> bool {
    problems.iter().any(|problem| problem.contains(text))
}

#[test]
fn ordinary_content_passes() {
    let checked = check(
        r#"<h1 class="text-2xl">Kits</h1>
           <p>Borrow a <a href="/library-kits">kit</a> or <a href="https://example.org">read more</a>.</p>
           <img src="/-uploaded/01M3AC977GY2W0R6FF0SHAWXFE" alt="A kit">
           <details class="ss-accordion-accessible"><summary>More</summary><p>Inside</p></details>
           <svg class="w-5 h-5" viewBox="0 0 24 24" fill="none"><path d="M19 9l-7 7-7-7"/></svg>"#,
    );

    check!(checked.problems.is_empty(), "{:?}", checked.problems);
    check!(checked.advice.is_empty(), "{:?}", checked.advice);
    check!(checked.classes.contains("text-2xl"));
    check!(checked.classes.contains("w-5"));
}

#[test]
fn nothing_that_runs_gets_in() {
    let found = problems(
        r#"<script>alert(1)</script>
           <p onclick="alert(1)">Hi</p>
           <a href="javascript:alert(1)">x</a>
           <iframe src="https://evil.example/frame"></iframe>
           <form><input name="q"></form>"#,
    );

    check!(mentions(&found, "<script> is not allowed"));
    check!(mentions(&found, "onclick"));
    check!(mentions(&found, "javascript:alert(1)"));
    check!(mentions(&found, "evil.example"));
    check!(mentions(&found, "<form>"));
    check!(mentions(&found, "<input>"));
}

#[test]
fn styles_of_its_own_are_refused_in_favour_of_classes() {
    let found = problems(r#"<style>p{color:red}</style><p style="color:red">Hi</p>"#);

    check!(mentions(&found, "<style> is not allowed"));
    check!(mentions(&found, "The style attribute (on <p>)"));
}

#[test]
fn youtube_frames_are_allowed() {
    check!(
        problems(
            r#"<iframe src="https://www.youtube.com/embed/dQw4w9WgXcQ" title="A video"></iframe>"#
        )
        .is_empty()
    );
}

#[test]
fn pictures_must_be_kept_by_scistarter() {
    check!(
        problems(r#"<img src="https://thumbnail.scistarter.org/a.png?w=10" alt="">"#).is_empty()
    );
    check!(problems(r#"<img src="https://media.scistarter.org/a.png" alt="">"#).is_empty());

    let found = problems(r#"<img src="https://elsewhere.example/a.png" alt="">"#);
    check!(mentions(&found, "image library"));

    let found = problems(r#"<img srcset="/a.png 1x, https://elsewhere.example/b.png 2x" alt="">"#);
    check!(mentions(&found, "elsewhere.example"));
}

#[test]
fn conditions_are_collected_and_misnamed_ones_refused() {
    let checked = check(
        r#"<p class="when-signed-in">Welcome back</p>
           <p class="when-badge-ambassador">Ambassadors' corner</p>
           <p class="when-badge-wizard">?</p>"#,
    );

    check!(checked.conditions.contains(&Condition::SignedIn));
    check!(
        checked
            .conditions
            .contains(&Condition::HasBadge(Badge::SciStarterAmbassador))
    );
    check!(mentions(&checked.problems, "when-badge-wizard"));
    check!(!checked.classes.contains("when-signed-in"));
}

#[test]
fn arbitrary_values_are_refused() {
    let found = problems(r#"<p class="bg-[#123456]">x</p>"#);

    check!(mentions(&found, "bg-[#123456] is an arbitrary value"));
}

#[test]
fn widgets_are_checked_by_the_widget() {
    check!(
        problems(r#"<ss-widget name="webinar_list" groups="Audience: Educators"></ss-widget>"#)
            .is_empty()
    );

    check!(mentions(
        &problems(r#"<ss-widget name="nothing"></ss-widget>"#),
        "no widget called nothing"
    ));
    check!(mentions(
        &problems(r#"<ss-widget name="webinar_list"></ss-widget>"#),
        "groups"
    ));
    check!(mentions(
        &problems(r#"<ss-widget></ss-widget>"#),
        "must name its widget"
    ));
}

#[test]
fn headings_and_alt_text_are_advised_on() {
    let checked = check(r#"<h2>One</h2><h4>Two</h4><img src="/a.png">"#);

    check!(checked.problems.is_empty());
    check!(mentions(&checked.advice, "no <h1>"));
    check!(mentions(&checked.advice, "skipping a level"));
    check!(mentions(&checked.advice, "alt text"));
}

#[test]
fn cleaning_keeps_what_a_page_may_hold() {
    let html = r#"<h1 class="text-2xl when-signed-in" data-x="1" aria-label="T">Kits</h1><ss-widget name="webinar_list" groups="A: b"></ss-widget><svg viewBox="0 0 24 24"><path d="M1 1"></path></svg><a href="/x" target="_blank">x</a>"#;

    let cleaned = clean(html);

    check!(cleaned.contains(r#"class="text-2xl when-signed-in""#));
    check!(cleaned.contains(r#"data-x="1""#));
    check!(cleaned.contains(r#"<ss-widget name="webinar_list" groups="A: b">"#));
    check!(cleaned.contains("<svg"));
    check!(cleaned.contains("<path"));
    check!(cleaned.contains(r#"target="_blank""#));
}

#[test]
fn cleaning_removes_what_a_page_may_not_hold() {
    let cleaned = clean(r#"<p onclick="x()" style="color:red">Hi</p><script>bad()</script>"#);

    check!(cleaned == "<p>Hi</p>");
}
