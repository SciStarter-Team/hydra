// Analytics that only the browser can observe. Both halves report through
// sendBeacon, which survives the page unload that a same-tab navigation
// triggers and never holds up the page.

// Outbound external-link clicks.
//
// A single delegated click listener reports outbound clicks to /-clickthrough
// and lets the link navigate directly, so links stay plain hrefs and the server
// never has to rewrite them. Links opt out with `data-no-track` (e.g. social
// share-intent links, which are recorded as shares, not clickthroughs). A
// link marked `data-visit`, or inside something marked so, is a visit to the
// project whose page it's on, as orrery counts one: a project's Visit button,
// and every link in what the project wrote of itself (its description and how
// to get started), the site's own links among them.
(function () {
  document.addEventListener(
    "click",
    function (event) {
      var anchor = event.target && event.target.closest
        ? event.target.closest("a[href]")
        : null;
      if (!anchor || anchor.hasAttribute("data-no-track")) return;

      // anchor.href is the browser-resolved absolute URL.
      var url = anchor.href;
      if (!/^https?:\/\//i.test(url)) return;

      var visit = anchor.closest("[data-visit]") !== null;

      // Same-origin links are navigations, not outbound clickthroughs, unless
      // following one is a visit.
      if (!visit && (url === location.origin || url.indexOf(location.origin + "/") === 0)) return;

      if (!navigator.sendBeacon) return;
      try {
        navigator.sendBeacon(
          "/-clickthrough",
          new Blob(
            [
              JSON.stringify({
                to_url: url,
                from_path: location.pathname,
                visit: visit,
              }),
            ],
            { type: "application/json" }
          )
        );
      } catch (e) {}
    },
    true // capture phase, so we still see clicks if a handler stops propagation
  );
})();

// Views of pages the browser fetched speculatively.
//
// A prefetched or prerendered page is requested before anyone decides to look
// at it, so the server does not count that request (PageRequest in
// src/middleware/analytics.rs). When the page is then shown, the browser uses
// the response it already has and asks the server for nothing. So the server
// answers such a request with a signed view beacon in the page's head, and
// this posts it to /-pageview once the page is shown.
//
// Only a page served for a prefetch carries a beacon: every other page was
// counted by the server when it was served.
(function () {
  if (!navigator.sendBeacon) return;

  var beacon = document.querySelector('meta[name="view-beacon"]');
  if (!beacon) return;

  function report() {
    try {
      navigator.sendBeacon(
        "/-pageview",
        new Blob(
          [
            JSON.stringify({
              path: beacon.dataset.path,
              query: beacon.dataset.query,
              signature: beacon.content,
              referrer: document.referrer,
            }),
          ],
          { type: "application/json" }
        )
      );
    } catch (e) {}
  }

  // Still hidden in a prerender: report when, and only if, it is shown.
  if (document.prerendering) {
    document.addEventListener("prerenderingchange", report, { once: true });
    return;
  }

  // A page brought back by Back or Forward is a revisit, which is never
  // counted, even when the copy the browser kept is the one it prefetched.
  var nav =
    performance.getEntriesByType && performance.getEntriesByType("navigation")[0];
  if (nav && nav.type === "back_forward") return;

  report();
})();
