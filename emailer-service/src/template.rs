use aho_corasick::AhoCorasick;
use anyhow::Error;

/// What a template is, which decides how a merged value is written into it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Merged {
    /// An email's HTML body. A merge value is text -- a name, a title, a
    /// link, something someone typed -- and goes in as that text, escaped,
    /// with its line breaks kept; never as markup, whoever wrote it.
    Html,
    /// Plain text, such as the subject line: the value goes in as it is.
    Text,
}

/// Merge `template`'s `{{FIELD}}`s with their values, written in as what the
/// template is (`into`). One pass, so a value is never itself merged.
pub fn merge_template(
    template: &str,
    field_names: &[String],
    field_values: &[String],
    into: Merged,
) -> Result<String, Error> {
    if field_names.len() != field_values.len() {
        anyhow::bail!("Field names and values must have the same length");
    }

    // Build patterns like {{FIELD_NAME}}
    let patterns: Vec<String> = field_names
        .iter()
        .map(|name| format!("{{{{{}}}}}", name))
        .collect();

    let ac = AhoCorasick::new(&patterns)?;

    Ok(match into {
        Merged::Text => ac.replace_all(template, field_values),
        Merged::Html => {
            let written: Vec<String> = field_values.iter().map(|value| as_html(value)).collect();
            ac.replace_all(template, &written)
        }
    })
}

/// Text as HTML: escaped, with each line break a `<br>`.
fn as_html(text: &str) -> String {
    let mut html = String::with_capacity(text.len());
    let text = text.replace("\r\n", "\n");
    for c in text.chars() {
        match c {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            '"' => html.push_str("&quot;"),
            '\'' => html.push_str("&#39;"),
            '\n' => html.push_str("<br>"),
            c => html.push(c),
        }
    }
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_merge_template() {
        let template = "Hello {{FIRST_NAME}}, your email is {{EMAIL}}";
        let field_names = vec!["FIRST_NAME".to_string(), "EMAIL".to_string()];
        let field_values = vec!["Alice".to_string(), "alice@example.com".to_string()];

        let result = merge_template(template, &field_names, &field_values, Merged::Text).unwrap();
        assert_eq!(result, "Hello Alice, your email is alice@example.com");
    }

    /// Per-send values reach the merge upper-cased (see `processor.rs`), which
    /// is the only spelling a template carries: the orrery import rewrites
    /// `{project_name}` to `{{PROJECT_NAME}}`, and every caller passing one
    /// spells it `project_name`. Both the body and the subject are merged from
    /// this same field set.
    #[test]
    fn a_per_send_value_matches_the_upper_case_field_a_template_carries() {
        let template = "Regarding Your SciStarter Submission: {{PROJECT_NAME}}";
        let names = vec!["project_name".to_string().to_uppercase()];
        let values = vec!["Project Squirrel".to_string()];

        let result = merge_template(template, &names, &values, Merged::Text).unwrap();

        assert_eq!(
            result,
            "Regarding Your SciStarter Submission: Project Squirrel"
        );
    }

    #[test]
    fn test_merge_template_missing_fields() {
        let template = "Hello {{FIRST_NAME}}, {{MISSING}} field";
        let field_names = vec!["FIRST_NAME".to_string()];
        let field_values = vec!["Bob".to_string()];

        let result = merge_template(template, &field_names, &field_values, Merged::Text).unwrap();
        // Missing fields remain unchanged
        assert_eq!(result, "Hello Bob, {{MISSING}} field");
    }

    /// A value is text wherever it goes into the body: someone who names a
    /// project, or themselves, can't write markup into the mail.
    #[test]
    fn a_value_is_written_into_html_as_text() {
        let template = r#"<p>New: <a href="{{LINK}}">{{PROJECT_NAME}}</a></p><p>{{BODY}}</p>"#;
        let names = vec![
            "LINK".to_string(),
            "PROJECT_NAME".to_string(),
            "BODY".to_string(),
        ];
        let values = vec![
            "https://scistarter.org/p?a=1&b=2".to_string(),
            r#"<a href="https://evil.example">Fish</a> & "Chips""#.to_string(),
            "one\r\ntwo".to_string(),
        ];

        let result = merge_template(template, &names, &values, Merged::Html).unwrap();

        assert_eq!(
            result,
            "<p>New: <a href=\"https://scistarter.org/p?a=1&amp;b=2\">&lt;a href=&quot;https://evil.example&quot;&gt;Fish&lt;/a&gt; &amp; &quot;Chips&quot;</a></p><p>one<br>two</p>"
        );
    }

    /// The subject is plain text, not HTML, so it takes values as they are.
    #[test]
    fn a_subject_takes_values_as_they_are() {
        let names = vec!["PROJECT_NAME".to_string()];
        let values = vec!["Fish & Chips".to_string()];
        let result =
            merge_template("About {{PROJECT_NAME}}", &names, &values, Merged::Text).unwrap();
        assert_eq!(result, "About Fish & Chips");
    }

    /// A value holding a field's name isn't merged again.
    #[test]
    fn a_value_is_never_itself_merged() {
        let names = vec!["A".to_string(), "B".to_string()];
        let values = vec!["{{B}}".to_string(), "secret".to_string()];
        let result = merge_template("{{A}}", &names, &values, Merged::Html).unwrap();
        assert_eq!(result, "{{B}}");
    }
}
