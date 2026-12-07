//! What a request says about htmx.

use poem::Request;

/// Whether `req` comes from htmx, which wants a fragment to swap in rather
/// than a whole page.
pub fn from_htmx(req: &Request) -> bool {
    req.headers().contains_key("HX-Request")
}
