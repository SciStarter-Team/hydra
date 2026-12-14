//! The scopes a client may ask for, what each lets it do, and which
//! protected resource (if any) a grant of it is good at.

use std::str::FromStr;

use super::resource::{self, ProtectedResource};

/// One scope a client may be granted.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    strum::EnumString,
    strum::AsRefStr,
    strum::IntoStaticStr,
    strum::EnumIter,
)]
#[strum(serialize_all = "lowercase")]
pub enum Scope {
    /// Sign in with SciStarter (OpenID Connect).
    OpenId,
    Profile,
    Email,
    Participation,
    /// Work on the site's pages through the editor MCP, as the person who
    /// granted it.
    Pages,
}

impl Scope {
    /// Its name on the wire, as a `scope` string carries it.
    pub fn name(self) -> &'static str {
        self.into()
    }

    /// What a grant of this scope lets the client do, as the consent page
    /// tells the person asked: plain words, completing "It will be able to…".
    pub fn consent(&self) -> &'static str {
        match self {
            Scope::OpenId => "know who you are on SciStarter",
            Scope::Profile => "see your name and profile",
            Scope::Email => "see your email address",
            Scope::Participation => "see the projects you take part in",
            Scope::Pages => {
                "read SciStarter's pages, write drafts of them, and publish or unpublish \
                 them, as you"
            }
        }
    }

    /// The resource a token carrying this scope is used at, for a scope that
    /// is only good at one; `None` for the provider's own scopes, used at its
    /// own endpoints.
    pub fn resource(&self) -> Option<&'static ProtectedResource> {
        match self {
            Scope::Pages => Some(&resource::EDITOR_MCP),
            Scope::OpenId | Scope::Profile | Scope::Email | Scope::Participation => None,
        }
    }

    /// Whether granting this scope needs the person granting it to be a
    /// content editor.
    pub fn needs_editor(&self) -> bool {
        matches!(self, Scope::Pages)
    }
}

/// The scopes a client that introduced itself (by registering, or by a
/// metadata document) may ask for: only those good at one of the site's
/// protected resources. Signing people in with SciStarter, and reading their
/// profile, is for the applications staff register.
pub fn for_public_clients() -> Vec<String> {
    use strum::IntoEnumIterator;

    Scope::iter()
        .filter(|scope| scope.resource().is_some())
        .map(|scope| scope.name().to_string())
        .collect()
}

/// The scopes of a space-separated `scope` string, or the first word that
/// names none.
pub fn parse(scope: &str) -> Result<Vec<Scope>, String> {
    scope
        .split_whitespace()
        .map(|word| Scope::from_str(word).map_err(|_| word.to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn scopes_parse_from_their_wire_names() {
        check!(parse("openid pages") == Ok(vec![Scope::OpenId, Scope::Pages]));
        check!(parse("") == Ok(vec![]));
        check!(parse("openid admin") == Err("admin".to_string()));
    }

    #[test]
    fn only_pages_needs_an_editor_or_a_resource() {
        use strum::IntoEnumIterator;

        for scope in Scope::iter() {
            check!(scope.needs_editor() == (scope == Scope::Pages));
            check!(scope.resource().is_some() == (scope == Scope::Pages));
        }
    }
}
