// The site's share counting, and the share controls of the badge pages
// (crate::share::ShareLinks) and the exchange widgets. The detail pages
// share through the share widget, <scistarter-share> (/-widget/share.js),
// which tells the page of each share by an event.
//
// A classic script's top-level declarations share one scope with every other
// script on the page, so the file keeps its own in a scope of its own; what
// it offers the page it sets on `window` by name.
(() => {
"use strict";

// Record a share-button click for analytics. A share is an action, not an
// external-content clickthrough, so it posts to the dedicated share-click
// endpoint (which logs to the `share_events` table) via sendBeacon, leaving the
// default link navigation untouched. The element supplies:
//   data-share-target   entity ULID
//   data-share-platform facebook | twitter | instagram | linkedin
window.ssRecordShare = function (el) {
  const target = el && el.dataset ? el.dataset.shareTarget : null;
  const platform = el && el.dataset ? el.dataset.sharePlatform : null;
  if (target && platform && navigator.sendBeacon) {
    try {
      navigator.sendBeacon(
        `/-detail/${encodeURIComponent(target)}/share-click/${encodeURIComponent(platform)}`
      );
    } catch (e) {}
  }
};

// The share widget's shares, counted against the entity its element names
// (data-share-target). X was Twitter when the counts began, and keeps the
// name there; copies of the message or the link aren't counted.
const ssCountedPlatforms = { facebook: "facebook", x: "twitter", linkedin: "linkedin", instagram: "instagram" };
document.addEventListener("scistarter-share", (event) => {
  const platform = ssCountedPlatforms[event.detail && event.detail.platform];
  const widget = event.target;
  if (!platform || !(widget instanceof Element) || !widget.dataset.shareTarget) return;
  window.ssRecordShare({ dataset: { shareTarget: widget.dataset.shareTarget, sharePlatform: platform } });
});

// Instagram has no web address that starts a post, so its control hands the
// page's picture to the device's share sheet (which lists Instagram where the
// app is installed) and copies a caption and link to paste. It's offered only
// where that can work: a device whose main pointer is a finger, whose browser
// can share files; never on a desktop. Orrery's share links make the same
// test (templates/components/share/links.stpl.html there).
//
// The control is rendered hidden, marked `data-share-instagram`, and
// supplies:
//   data-share-url     canonical page URL
//   data-share-image   absolute URL of the page's picture (may be empty)
//   data-share-caption suggested caption (the page's title)
function ssOffersInstagram() {
  if (!window.matchMedia("(pointer: coarse)").matches) return false;
  try {
    const probe = new File([new Blob([""], { type: "image/jpeg" })], "probe.jpg", { type: "image/jpeg" });
    return !!(navigator.canShare && navigator.canShare({ files: [probe] }));
  } catch (e) {
    return false;
  }
}

// Shows the Instagram controls within `scope`, where they can work.
function ssRevealInstagram(scope) {
  if (!ssOffersInstagram()) return;
  scope.querySelectorAll("[data-share-instagram][hidden]").forEach((control) => {
    control.hidden = false;
  });
}

// The share dialog arrives later, by htmx, and is shown its control then.
document.addEventListener("DOMContentLoaded", () => ssRevealInstagram(document));
document.addEventListener("htmx:after:process", (event) => {
  if (event.target instanceof Element) ssRevealInstagram(event.target);
});

// The picture at `src` as a file to share, or null.
async function ssImageAsFile(src) {
  if (!src) return null;
  try {
    const response = await fetch(src, { mode: "cors" });
    if (!response.ok) return null;
    const blob = await response.blob();
    const type = blob.type || "image/jpeg";
    const ext = (type.split("/")[1] || "jpg").replace("jpeg", "jpg");
    return new File([blob], `scistarter-share.${ext}`, { type });
  } catch (e) {
    return null;
  }
}

// Copies "title, blank line, address", then hands the title, the address and
// the picture to the share sheet. A share that fails other than by the
// visitor's own cancelling opens Instagram, where the caption can be pasted.
window.ssShareToInstagram = async function (btn) {
  window.ssRecordShare(btn);

  const url = btn.dataset.shareUrl || "";
  const caption = btn.dataset.shareCaption || "";
  try {
    await navigator.clipboard.writeText([caption, url].filter(Boolean).join("\n\n"));
  } catch (e) {}

  try {
    const payload = { text: caption, url };
    const file = await ssImageAsFile(btn.dataset.shareImage);
    if (file) payload.files = [file];
    await navigator.share(payload);
  } catch (e) {
    if (!e || e.name !== "AbortError") {
      window.open("https://www.instagram.com/", "_blank", "noopener");
    }
  }
};
})();
