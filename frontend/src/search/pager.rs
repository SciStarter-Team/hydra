//! The finders' page links, in the detail look: the same links as every
//! numbered list of results ([`NumberedPagination`]), drawn as orrery's
//! finders draw them (`templates/finder/pager.stpl.html`).

use sailfish::TemplateOnce;

use crate::component::{NumberedPagination, pagination::PageItem};

#[derive(Clone, TemplateOnce)]
#[template(path = "finder/pager.stpl.html")]
pub struct Pager {
    links: NumberedPagination,
}

impl Pager {
    /// The links for page `page` of `total` results, `size` to a page,
    /// where `address` says where each page is. None when one page holds
    /// them all.
    pub fn new(page: u32, total: u32, size: u32, address: impl Fn(u32) -> String) -> Option<Pager> {
        let last = total.div_ceil(size.max(1));
        NumberedPagination::new(page.clamp(1, last.max(1)), last, address)
            .map(|links| Pager { links })
    }
}
