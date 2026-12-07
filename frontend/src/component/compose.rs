//! Writing a message, wherever a project's editors' pages offer to: to
//! participants, or as a reply. As orrery's `project::compose`, but for
//! one thing: a reply goes on in its conversation, under its subject, and
//! has none of its own.

use sailfish::TemplateOnce;
use serde::Deserialize;

/// A message being written, or what came of sending it: that it's sent, or
/// why it wasn't, over what was written, kept to try again.
#[derive(TemplateOnce)]
#[template(path = "component/compose.stpl.html")]
pub struct Compose {
    /// The element's id, which htmx swaps.
    pub id: &'static str,

    /// Where the message is posted.
    pub action: String,

    /// What it's about, unless it's a reply.
    pub subject: Option<String>,
    pub body: String,
    pub outcome: Option<Result<String, String>>,

    /// Whether it's in a dialog, which closes once it's done with.
    pub dialog: bool,

    /// Fields outside it that go with it (an htmx selector): who it's to,
    /// when they're chosen elsewhere on the page.
    pub include: Option<&'static str>,
}

impl Compose {
    /// A blank message, posted to `action`.
    pub fn new(id: &'static str, action: String) -> Compose {
        Compose {
            id,
            action,
            subject: Some(String::new()),
            body: String::new(),
            outcome: None,
            dialog: false,
            include: None,
        }
    }

    /// A reply, in its conversation, which has the subject.
    pub fn reply(self) -> Compose {
        Compose {
            subject: None,
            ..self
        }
    }

    pub fn in_dialog(self) -> Compose {
        Compose {
            dialog: true,
            ..self
        }
    }

    pub fn including(self, include: &'static str) -> Compose {
        Compose {
            include: Some(include),
            ..self
        }
    }

    /// This message, `written`, and what came of sending it: once it's
    /// sent, a blank one follows; refused, it's kept to try again.
    pub fn sent(self, written: Written, outcome: Result<String, String>) -> Compose {
        let (subject, body) = match outcome {
            Ok(_) => (String::new(), String::new()),
            Err(_) => (written.subject, written.body),
        };
        Compose {
            subject: self.subject.as_ref().map(|_| subject),
            body,
            outcome: Some(outcome),
            ..self
        }
    }

    /// Why `written` can't be sent as this message, if it can't.
    pub fn problem(&self, written: &Written) -> Option<&'static str> {
        let body = written.body.trim().is_empty();
        match self.subject {
            Some(_) => (body || written.subject.trim().is_empty())
                .then_some("A message needs a subject and a body."),
            None => body.then_some("A reply needs a body."),
        }
    }
}

/// What was written, as posted.
#[derive(Debug, Default, Clone, PartialEq, Eq, Deserialize)]
pub struct Written {
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub body: String,
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    fn written() -> Written {
        Written {
            subject: "Thanks".into(),
            body: "For your help".into(),
        }
    }

    #[test]
    fn a_message_sent_leaves_a_blank_one_and_one_refused_is_kept() {
        let blank = || Compose::new("note", "/send".into());

        let sent = blank().sent(written(), Ok("Sent.".into()));
        check!(sent.subject.as_deref() == Some(""));
        let html = sent.render_once().unwrap();
        check!(html.contains(r#"role="status">Sent.</p>"#));

        let refused = blank().sent(written(), Err("Not now.".into()));
        check!(refused.subject.as_deref() == Some("Thanks"));
        let html = refused.render_once().unwrap();
        check!(html.contains(r#"role="alert">Not now.</p>"#));
        check!(html.contains(">For your help</textarea>"));
    }

    #[test]
    fn a_message_needs_words_in_both_and_a_reply_in_its_body() {
        let message = Compose::new("note", "/send".into());
        check!(message.problem(&written()) == None);
        let blank_body = Written {
            body: "  ".into(),
            ..written()
        };
        check!(message.problem(&blank_body).is_some());
        let no_subject = Written {
            subject: String::new(),
            ..written()
        };
        check!(message.problem(&no_subject).is_some());

        let reply = Compose::new("reply", "/reply".into()).reply();
        check!(reply.problem(&no_subject) == None);
        check!(reply.problem(&blank_body).is_some());
        let html = reply.render_once().unwrap();
        check!(!html.contains(r#"name="subject""#));
    }
}
