//! A project's or an event's social media accounts, which the share widget
//! mentions it by: its Facebook, Instagram and LinkedIn pages and its name
//! on X. Both forms ask for them alike ([`SocialAccounts`]), check them alike
//! ([`Accounts::check`]) and save them alike ([`Account::saved`]), under the
//! same keys, as orrery's forms do (src/detail/form/social.rs there): keep
//! the two in step.
//!
//! An account may be typed as a handle or as its profile's address, and is
//! saved in one form: Facebook, Instagram and LinkedIn as their pages'
//! addresses, X as the bare name. Pages read a saved account however it was
//! saved, through [`common::social::Network::link`].

use sailfish::TemplateOnce;

use crate::{
    component::floating_field::{FieldKind, FloatingField, FormErrors},
    web_address::is_web_address,
};

/// One of the accounts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Account {
    Facebook,
    Instagram,
    LinkedIn,
    X,
}

impl Account {
    /// Every account, in the order the forms ask for them.
    pub const ALL: [Account; 4] = [
        Account::Facebook,
        Account::Instagram,
        Account::LinkedIn,
        Account::X,
    ];

    /// The key it's submitted and saved under.
    pub fn key(self) -> &'static str {
        match self {
            Account::Facebook => "facebook_page",
            Account::Instagram => "instagram_page",
            Account::LinkedIn => "linkedin_page",
            Account::X => "twitter_name",
        }
    }

    /// The field's label.
    pub fn label(self) -> &'static str {
        match self {
            Account::Facebook => "Facebook page",
            Account::Instagram => "Instagram account",
            Account::LinkedIn => "LinkedIn page",
            Account::X => "X account",
        }
    }

    /// What the field's placeholder shows.
    fn hint(self) -> &'static str {
        match self {
            Account::Facebook => "e.g., https://www.facebook.com/yourpage",
            Account::Instagram => "e.g., @yourname",
            Account::LinkedIn => "e.g., https://www.linkedin.com/company/yourname",
            Account::X => "e.g., @yourname",
        }
    }

    /// An account as it may be typed, which the schema page shows.
    pub fn example(self) -> &'static str {
        self.hint().trim_start_matches("e.g., ")
    }

    /// The hosts its profiles' addresses are on.
    fn hosts(self) -> &'static [&'static str] {
        match self {
            Account::Facebook => &["facebook.com", "fb.com", "fb.me"],
            Account::Instagram => &["instagram.com"],
            Account::LinkedIn => &["linkedin.com"],
            Account::X => &["x.com", "twitter.com"],
        }
    }

    /// What's said of an account typed in a way it can't be read.
    fn problem(self) -> &'static str {
        match self {
            Account::Facebook => {
                "Enter the Facebook page's whole address, such as https://www.facebook.com/yourpage."
            }
            Account::Instagram => {
                "Enter the Instagram name, such as @yourname, or the profile's address."
            }
            Account::LinkedIn => {
                "Enter the LinkedIn page's whole address, such as https://www.linkedin.com/company/yourname."
            }
            Account::X => "Enter the name on X, such as @yourname, or the profile's address.",
        }
    }

    /// What `typed` is saved as: a page's address, or the bare name on X;
    /// empty when nothing was typed. `Err` says why it can't be read.
    pub fn saved(self, typed: &str) -> Result<String, &'static str> {
        let typed = typed.trim();
        if typed.is_empty() {
            return Ok(String::new());
        }
        match self {
            Account::Facebook | Account::LinkedIn => self.address(typed).ok_or(self.problem()),
            Account::Instagram => self
                .name(typed, 30, |c| {
                    c.is_ascii_alphanumeric() || c == '.' || c == '_'
                })
                .map(|name| format!("https://www.instagram.com/{name}/"))
                .ok_or(self.problem()),
            Account::X => self
                .name(typed, 15, |c| c.is_ascii_alphanumeric() || c == '_')
                .ok_or(self.problem()),
        }
    }

    /// What's saved of `typed`: [`Account::saved`], or `typed` as it is
    /// when it can't be read, which only an account left as it was saved
    /// before these rules can be ([`Accounts::check`]).
    pub fn kept(self, typed: &str) -> String {
        self.saved(typed)
            .unwrap_or_else(|_| typed.trim().to_string())
    }

    /// `typed` as a whole address on one of the network's hosts, the
    /// scheme added when it was left off ("facebook.com/yourpage").
    fn address(self, typed: &str) -> Option<String> {
        let whole = if typed.contains("://") {
            typed.to_string()
        } else {
            format!("https://{typed}")
        };
        if !is_web_address(&whole) {
            return None;
        }
        let host = url::Url::parse(&whole).ok()?.host_str()?.to_lowercase();
        self.hosts()
            .iter()
            .any(|known| host == *known || host.ends_with(&format!(".{known}")))
            .then_some(whole)
    }

    /// The name in `typed`, a handle ("@yourname", "yourname") or a
    /// profile's address, if it's no longer than `longest` and made of
    /// characters `allowed` takes.
    fn name(self, typed: &str, longest: usize, allowed: impl Fn(char) -> bool) -> Option<String> {
        let name = match self.address(typed) {
            Some(address) => url::Url::parse(&address)
                .ok()?
                .path_segments()?
                .find(|segment| !segment.is_empty())?
                .to_string(),
            None => typed.strip_prefix('@').unwrap_or(typed).to_string(),
        };
        let name = name.strip_prefix('@').unwrap_or(&name).to_string();
        (!name.is_empty() && name.chars().count() <= longest && name.chars().all(allowed))
            .then_some(name)
    }
}

/// The accounts, as typed or saved.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Accounts<'a> {
    pub facebook: &'a str,
    pub instagram: &'a str,
    pub linkedin: &'a str,
    pub x: &'a str,
}

impl<'a> Accounts<'a> {
    /// The account typed for `account`.
    pub fn get(&self, account: Account) -> &'a str {
        match account {
            Account::Facebook => self.facebook,
            Account::Instagram => self.instagram,
            Account::LinkedIn => self.linkedin,
            Account::X => self.x,
        }
    }

    /// Tells in `errors` what's wrong with the accounts `changed` says were
    /// changed from what was saved. One left as it was saved isn't checked
    /// again, so that an account saved before these rules can be kept.
    pub fn check(&self, errors: &mut FormErrors, changed: impl Fn(Account) -> bool) {
        for account in Account::ALL {
            if changed(account)
                && let Err(problem) = account.saved(self.get(account))
            {
                errors.refuse(account.key(), problem);
            }
        }
    }
}

/// What a form's accounts are of, which its words name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Of {
    Event,
    Project,
}

/// The accounts' fields, under their own heading in the section on helping
/// people discover the project or event, in either form.
#[derive(TemplateOnce)]
#[template(path = "site/social_accounts.stpl.html")]
pub struct SocialAccounts {
    help: &'static str,
    facebook: FloatingField,
    instagram: FloatingField,
    linkedin: FloatingField,
    x: FloatingField,
}

impl SocialAccounts {
    /// The accounts on a form for `of`, answered as `accounts`, with the
    /// problems in `errors`.
    pub fn of(of: Of, accounts: Accounts<'_>, errors: &FormErrors) -> SocialAccounts {
        let field = |account: Account| {
            FloatingField::new(
                FieldKind::Text,
                account.key(),
                account.label(),
                accounts.get(account),
            )
            .hint(account.hint())
            .described_by("add-social-help")
            .errors(errors)
        };
        SocialAccounts {
            help: match of {
                Of::Event => {
                    "Add your event or organization’s social media accounts so people can mention you when sharing on social media."
                }
                Of::Project => {
                    "Add your project or organization’s social media accounts so people can mention you when sharing on social media."
                }
            },
            facebook: field(Account::Facebook),
            instagram: field(Account::Instagram),
            linkedin: field(Account::LinkedIn),
            x: field(Account::X),
        }
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn an_account_on_x_is_saved_as_its_bare_name() {
        for typed in [
            "@SciStarter",
            "SciStarter",
            "https://x.com/SciStarter",
            "twitter.com/SciStarter/",
        ] {
            check!(
                Account::X.saved(typed) == Ok("SciStarter".to_string()),
                "{typed}"
            );
        }
        check!(Account::X.saved("  ") == Ok(String::new()));
        check!(Account::X.saved("Sci Starter").is_err());
        check!(Account::X.saved("https://example.org/SciStarter").is_err());
        check!(Account::X.saved("a_name_far_too_long_for_x").is_err());
    }

    #[test]
    fn an_instagram_account_is_saved_as_its_profiles_address() {
        for typed in [
            "@scistarter",
            "scistarter",
            "instagram.com/scistarter",
            "https://www.instagram.com/scistarter/?hl=en",
        ] {
            check!(
                Account::Instagram.saved(typed)
                    == Ok("https://www.instagram.com/scistarter/".to_string()),
                "{typed}"
            );
        }
        check!(Account::Instagram.saved("sci starter").is_err());
    }

    #[test]
    fn a_page_is_saved_as_its_whole_address_on_its_network() {
        check!(
            Account::Facebook.saved("facebook.com/SciStarter")
                == Ok("https://facebook.com/SciStarter".to_string())
        );
        check!(
            Account::LinkedIn.saved("https://www.linkedin.com/company/scistarter/")
                == Ok("https://www.linkedin.com/company/scistarter/".to_string())
        );
        check!(
            Account::Facebook
                .saved("https://example.org/SciStarter")
                .is_err()
        );
        check!(Account::LinkedIn.saved("scistarter").is_err());
    }

    /// What's saved reads back as the share widget mentions it.
    #[test]
    fn a_saved_account_is_read_as_the_widget_mentions_it() {
        let handles = crate::share::Handles::of(
            &Account::X.kept("@SciStarter"),
            &Account::Instagram.kept("@scistarter"),
            &Account::Facebook.kept("facebook.com/SciStarter"),
            &Account::LinkedIn.kept("linkedin.com/company/scistarter"),
        );
        check!(handles.x.as_deref() == Some("SciStarter"));
        check!(handles.instagram.as_deref() == Some("scistarter"));
        check!(handles.facebook.as_deref() == Some("https://facebook.com/SciStarter"));
        check!(handles.linkedin.as_deref() == Some("https://linkedin.com/company/scistarter"));
    }

    #[test]
    fn only_a_changed_account_is_checked_and_an_unreadable_saved_one_is_kept() {
        let accounts = Accounts {
            facebook: "not a page",
            x: "also not a name",
            ..Accounts::default()
        };
        let mut errors = FormErrors::new();
        accounts.check(&mut errors, |account| account == Account::X);
        check!(errors.is_about("twitter_name"));
        check!(!errors.is_about("facebook_page"));
        check!(Account::Facebook.kept(accounts.facebook) == "not a page");
        check!(Account::Instagram.kept("") == "");
    }

    #[test]
    fn the_fields_are_a_subsection_with_their_own_heading() {
        let html = SocialAccounts::of(Of::Event, Accounts::default(), &FormErrors::new())
            .render_once()
            .unwrap();
        check!(html.contains(
            r#"<h3 id="add-subsection-social" class="add-subsection-title">Social media</h3>"#
        ));
        check!(!html.contains("<section"));
        check!(html.contains("Add your event or organization’s social media accounts"));
        for key in [
            "facebook_page",
            "instagram_page",
            "linkedin_page",
            "twitter_name",
        ] {
            check!(html.contains(&format!(r#"name="{key}""#)), "{key}");
        }
    }
}
