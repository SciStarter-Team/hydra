//! Accounts on social networks: how a save keeps one, and how a page links
//! to it.
//!
//! Some networks name an account by a handle, and some only by an address.
//! X and Instagram accounts are "@name". A Facebook account has no one
//! handle (`profile.php?id=…`, `/pages/…`, a vanity name), and a home page
//! is an address by nature. [`Network`] says which kind each network is.
//!
//! People type a profile's address about as often as its handle, whichever
//! the field asks for, and the records carry both: a user's
//! `instagram_profile` is a handle where a project's `instagram_page` is an
//! address, and a project's `twitter_name` is usually "@name" but sometimes
//! a bare name or an address. So every network reads either form when it
//! links one ([`Network::link`]): a handle network takes an address on its
//! own host for the handle its path begins with. A stored value is never
//! rewritten to make it readable, since synced ones are orrery's to change.
//!
//! What a save keeps is [`Network::stored`], orrery's `social_handle()`
//! rule, so that a handle typed in either site is kept the same way.

use url::Url;

/// A social network, or the open web, on which an account can be named.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Network {
    X,
    Instagram,
    Facebook,
    /// A home page or blog.
    Web,
}

/// A link to an account, ready to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    /// Where the link goes: always an `http` or `https` address.
    pub href: String,
    /// The account's handle with its "@", on a network that names accounts
    /// by handle.
    pub handle: Option<String>,
}

impl Network {
    /// What the network is called on a page.
    pub const fn label(self) -> &'static str {
        match self {
            Network::X => "X",
            Network::Instagram => "Instagram",
            Network::Facebook => "Facebook",
            Network::Web => "Website",
        }
    }

    /// How the network names accounts by handle, or `None` when it doesn't.
    const fn handles(self) -> Option<Handles> {
        match self {
            Network::X => Some(Handles {
                hosts: &["x.com", "twitter.com"],
                profile: "https://x.com/",
                profile_end: "",
                punctuation: &['_'],
            }),
            Network::Instagram => Some(Handles {
                hosts: &["instagram.com"],
                profile: "https://www.instagram.com/",
                profile_end: "/",
                punctuation: &['_', '.'],
            }),
            Network::Facebook | Network::Web => None,
        }
    }

    /// Whether the network names accounts by handle.
    pub const fn uses_handles(self) -> bool {
        self.handles().is_some()
    }

    /// What a save keeps of `typed`.
    ///
    /// On a handle network that is "@name", or "" for none: an address on
    /// one of the network's hosts is reduced to the name its path begins
    /// with, and the "@" is supplied. An address anywhere else names nobody
    /// on the network, and is kept as typed for its owner to see and
    /// correct. On any other network it is `typed` without the space around
    /// it.
    pub fn stored(self, typed: &str) -> String {
        let typed = typed.trim();

        let Some(handles) = self.handles() else {
            return typed.to_string();
        };

        if typed.is_empty() {
            return String::new();
        }

        let name = if typed.contains('/') {
            match handles.path_start_on_own_host(typed) {
                Some(name) => name,
                None => return typed.to_string(),
            }
        } else {
            typed.to_string()
        };

        let name = name.trim_start_matches('@');

        if name.is_empty() {
            String::new()
        } else {
            format!("@{name}")
        }
    }

    /// The link to the account `value` names, whichever form it was kept
    /// in, or `None` when it names none that can be linked.
    ///
    /// On a handle network `value` may be "@name", a bare name, or a profile
    /// address on one of the network's hosts, and the link is built from the
    /// handle, so each form of one account links to the same place. On any
    /// other network `value` is an address, read as `https` when it has no
    /// scheme, and only an `http` or `https` one is linked.
    pub fn link(self, value: &str) -> Option<Account> {
        let value = value.trim();

        if value.is_empty() {
            return None;
        }

        let Some(handles) = self.handles() else {
            return web_address(value).map(|href| Account { href, handle: None });
        };

        let handle = if value.contains('/') {
            handles.path_start_on_own_host(value)?
        } else {
            value.trim_start_matches('@').to_string()
        };

        if handle.is_empty() || !handle.chars().all(|c| handles.allows(c)) {
            return None;
        }

        Some(Account {
            href: format!("{}{handle}{}", handles.profile, handles.profile_end),
            handle: Some(format!("@{handle}")),
        })
    }
}

/// How a network names accounts by handle.
struct Handles {
    /// The hosts whose profile addresses name an account by its handle.
    hosts: &'static [&'static str],
    /// A profile's address is `profile`, the handle without its "@", then
    /// `profile_end`.
    profile: &'static str,
    profile_end: &'static str,
    /// What a handle may hold besides ASCII letters and digits.
    punctuation: &'static [char],
}

impl Handles {
    /// Whether `c` can appear in a handle.
    fn allows(&self, c: char) -> bool {
        c.is_ascii_alphanumeric() || self.punctuation.contains(&c)
    }

    /// The name the path of `address` begins with, when `address` is on one
    /// of the network's hosts. An address without a scheme is read as
    /// `https`.
    fn path_start_on_own_host(&self, address: &str) -> Option<String> {
        let url = if address.contains("://") {
            Url::parse(address)
        } else {
            Url::parse(&format!("https://{address}"))
        }
        .ok()?;

        let host = url.host_str()?;
        let host = host.strip_prefix("www.").unwrap_or(host);
        let host = host.strip_prefix("mobile.").unwrap_or(host);

        if !self.hosts.contains(&host) {
            return None;
        }

        Some(
            url.path()
                .trim_matches('/')
                .split('/')
                .next()
                .unwrap_or_default()
                .to_string(),
        )
    }
}

/// `value` as an `http` or `https` address, reading one without a scheme as
/// `https`, or `None` when it is no such address.
fn web_address(value: &str) -> Option<String> {
    let url = match Url::parse(value) {
        Ok(url) => url,
        Err(url::ParseError::RelativeUrlWithoutBase) => {
            Url::parse(&format!("https://{value}")).ok()?
        }
        Err(_) => return None,
    };

    let host = url.host_str()?;

    // Without a scheme, a value only counts as an address if it names a
    // host the way an address does.
    if !matches!(url.scheme(), "http" | "https") || !host.contains('.') {
        return None;
    }

    Some(url.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;

    #[test]
    fn a_handle_is_kept_with_its_at_whatever_was_typed() {
        for typed in [
            "birder",
            " @birder ",
            "@@birder",
            "https://www.instagram.com/birder/?hl=en",
            "instagram.com/birder",
            "http://mobile.instagram.com/birder/reels",
        ] {
            check!(Network::Instagram.stored(typed) == "@birder", "{typed:?}");
        }

        check!(Network::X.stored("https://twitter.com/birder") == "@birder");
        check!(Network::X.stored("x.com/birder") == "@birder");
    }

    #[test]
    fn an_address_elsewhere_is_kept_as_typed_and_nothing_is_kept_as_nothing() {
        check!(Network::Instagram.stored(" https://x.com/birder") == "https://x.com/birder");
        check!(Network::Instagram.stored("  ") == "");
        check!(Network::Instagram.stored("@") == "");
        check!(Network::X.stored("https://x.com/") == "");
    }

    #[test]
    fn an_address_network_keeps_the_address_as_typed() {
        check!(
            Network::Facebook.stored(" https://www.facebook.com/profile.php?id=12 ")
                == "https://www.facebook.com/profile.php?id=12"
        );
    }

    #[test]
    fn each_form_of_one_account_links_to_the_same_profile() {
        let birder = Some(Account {
            href: String::from("https://www.instagram.com/birder/"),
            handle: Some(String::from("@birder")),
        });

        for value in [
            "@birder",
            "birder",
            "https://www.instagram.com/birder/",
            "instagram.com/birder?igsh=x",
        ] {
            check!(Network::Instagram.link(value) == birder, "{value:?}");
        }

        let on_x = Some(Account {
            href: String::from("https://x.com/birder_1"),
            handle: Some(String::from("@birder_1")),
        });

        for value in [
            "@birder_1",
            "birder_1",
            "https://twitter.com/birder_1",
            "https://x.com/birder_1/status/9",
        ] {
            check!(Network::X.link(value) == on_x, "{value:?}");
        }
    }

    #[test]
    fn a_handle_network_links_nothing_that_names_nobody_on_it() {
        check!(Network::Instagram.link("https://x.com/birder").is_none());
        check!(Network::X.link("Birder Club").is_none());
        check!(Network::X.link("@").is_none());
        check!(Network::X.link("https://x.com/").is_none());
        check!(Network::X.link("").is_none());
    }

    #[test]
    fn an_address_network_links_only_a_web_address() {
        check!(
            Network::Facebook.link("https://www.facebook.com/profile.php?id=12")
                == Some(Account {
                    href: String::from("https://www.facebook.com/profile.php?id=12"),
                    handle: None,
                })
        );
        check!(
            Network::Web
                .link("example.org/blog")
                .map(|account| account.href)
                == Some(String::from("https://example.org/blog"))
        );

        for value in [
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            "data:text/html,hi",
            "mailto:a@example.org",
            "ftp://example.org/",
            "not an address",
            "localhost",
        ] {
            check!(Network::Web.link(value).is_none(), "{value:?}");
        }
    }
}
