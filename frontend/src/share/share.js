// <scistarter-share>: SciStarter's share dialog, the one copy that hydra's
// pages, orrery's pages and WordPress all load, from
// https://scistarter.org/-widget/share.js. Hydra serves it
// (src/share/script.rs), and puts before it what it takes from the site's
// code rather than keep a copy of: `GENERATED`, holding the site's colour
// and focus tokens as CSS (`css`), the Share and Close icons (`icons`), the
// networks' marks (`marks`) and SciStarter's own accounts (`site`).
//
// Its attributes, all text:
//   url          the address to share, as given (hydra and orrery add ?v=)
//   name         what's shared, its title
//   description  plain text; the message takes its first sentence
//   image        absolute address of its picture
//   kind         event | project | page, which the heading names
//   when         an upcoming event's date as words, such as "Jan 9"
//   state        upcoming | past | cancelled, for an event
//   handles      JSON of the organizer's accounts as entered, never guessed:
//                {"x":"name","instagram":"name","facebook":"url","linkedin":"url"}
//
// What's put inside it (the page's own Share control) opens the dialog;
// with nothing inside, it draws its own small Share button. It's styled in
// its shadow root, so a page's styles can't reach it. Each share and each
// copy is told to the page as a `scistarter-share` event, whose
// detail.platform is facebook | x | linkedin | instagram | copy-message |
// copy-link, for the page to count as it counts things. Sharing is never an
// Act of Science.

const HASHTAGS = "#citizenscience #actsofscience";

// How long an X post may be, and how long X counts any address as.
const X_LIMIT = 280;
const X_ADDRESS = 23;

// The first sentence of a description is at most this long.
const SENTENCE_LIMIT = 140;

// `text` cut at a word to at most `limit` characters, "…" included.
function cutAtWord(text, limit) {
  if (text.length <= limit) return text;
  const cut = text.slice(0, limit - 1);
  const space = cut.lastIndexOf(" ");
  const kept = space > limit / 2 ? cut.slice(0, space) : cut;
  return kept.replace(/[\s,;:.!?-]+$/, "") + "…";
}

// The first sentence of `text`, at most SENTENCE_LIMIT characters long.
function firstSentence(text) {
  const plain = (text || "").replace(/\s+/g, " ").trim();
  let end = plain.length;
  for (let i = 0; i < plain.length; i++) {
    if (".!?".includes(plain[i]) && (i + 1 === plain.length || plain[i + 1] === " ")) {
      end = i + 1;
      break;
    }
  }
  return cutAtWord(plain.slice(0, end), SENTENCE_LIMIT);
}

// The suggested message about `subject`, with `mentions` (handles with "@").
// Nothing in it is written by anything but these rules.
function compose(subject, mentions) {
  const about = firstSentence(subject.description);
  const lines = [];
  if (subject.kind === "page") {
    lines.push(subject.name);
    if (about) lines.push(about);
  } else {
    if (about) lines.push(about);
    if (subject.kind === "event" && (subject.state === "past" || subject.state === "cancelled")) {
      lines.push(subject.name);
    } else if (subject.kind === "event" && subject.when) {
      lines.push(`Join ${subject.name} on ${subject.when}.`);
    } else {
      lines.push(`Join ${subject.name}.`);
    }
  }
  if (mentions.length) lines.push(mentions.join(" "));
  lines.push(HASHTAGS);
  return lines.filter(Boolean).join("\n");
}

// Who a post on `network` mentions: the organizer's account there, then
// SciStarter's. Facebook and LinkedIn mention nobody, since "@name" pasted
// there tags no one.
function mentionsOn(network, handles) {
  if (network !== "x" && network !== "instagram") return [];
  const names = [handles[network], GENERATED.site[network]].filter(Boolean);
  const seen = new Set();
  return names
    .filter((name) => {
      const key = name.toLowerCase();
      if (seen.has(key)) return false;
      seen.add(key);
      return true;
    })
    .map((name) => "@" + name);
}

// The organizer's accounts from the `handles` attribute, or none.
function readHandles(value) {
  try {
    const handles = JSON.parse(value || "{}");
    return handles && typeof handles === "object" ? handles : {};
  } catch (e) {
    return {};
  }
}

// Instagram has no address that starts a post, so it's offered only where
// the device's share sheet can hand it the picture: a device whose main
// pointer is a finger, whose browser can share files. Never on a desktop.
function offersInstagram() {
  if (!window.matchMedia("(pointer: coarse)").matches) return false;
  try {
    const probe = new File([new Blob([""], { type: "image/jpeg" })], "probe.jpg", { type: "image/jpeg" });
    return !!(navigator.canShare && navigator.canShare({ files: [probe] }));
  } catch (e) {
    return false;
  }
}

// The picture at `src` as a file to share, or null.
async function imageAsFile(src) {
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

const NETWORKS = [
  { id: "instagram", name: "Instagram" },
  { id: "facebook", name: "Facebook" },
  { id: "x", name: "X" },
  { id: "linkedin", name: "LinkedIn" },
];

const STYLE = `
${GENERATED.css}
:host {
  display: contents;
}
.own {
  all: initial;
  box-sizing: border-box;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-height: 44px;
  padding: 6px 14px;
  border: 1px solid var(--color-primary-action);
  border-radius: 4px;
  background: #fff;
  color: var(--color-primary-action);
  font-family: var(--font-sans);
  font-size: 16px;
  line-height: 1.25;
  cursor: pointer;
}
.own svg {
  width: 1.25em;
  height: 1.25em;
  flex: none;
}
dialog {
  all: initial;
}
dialog:not([open]) {
  display: none;
}
dialog[open] {
  box-sizing: border-box;
  position: fixed;
  inset: 0;
  margin: auto;
  display: flex;
  flex-direction: column;
  /* Sized against the box it's fixed in, the window less any scrollbar,
     rather than the viewport units, which count a scrollbar in. */
  width: min(480px, calc(100% - 16px));
  /* The browser's own sheet sizes a modal dialog to its content, but
     "all: initial" takes that away: without it, a box fixed at inset 0
     stretches to fill the window. */
  height: fit-content;
  max-height: calc(100% - 16px - env(safe-area-inset-top, 0px) - env(safe-area-inset-bottom, 0px));
  overflow: hidden;
  border-radius: 4px;
  background: #fff;
  box-shadow: 0 8px 32px rgba(0, 0, 0, 0.18);
  color: var(--color-neutral-dark);
  font-family: var(--font-sans);
  font-size: 16px;
  line-height: 1.5;
  text-align: start;
}
dialog::backdrop {
  background: rgba(0, 0, 0, 0.3);
}
*, *::before, *::after {
  box-sizing: border-box;
}
.top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 12px 8px 4px 20px;
}
h2 {
  margin: 0;
  color: var(--color-primary-dark);
  font: 600 22px/1.25 var(--font-sans);
}
.close {
  all: initial;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 44px;
  height: 44px;
  border-radius: 4px;
  color: var(--color-neutral-dark);
  cursor: pointer;
}
.close svg {
  width: 22px;
  height: 22px;
}
.body {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
  overscroll-behavior: contain;
  padding: 8px 20px 16px;
}
.subject {
  display: flex;
  align-items: center;
  gap: 12px;
  margin-bottom: 16px;
}
.subject img {
  flex: none;
  width: 72px;
  height: 72px;
  object-fit: cover;
  border-radius: 4px;
  background: var(--color-neutral-xlight);
}
.subject img:not([src]), .subject img[src=""] {
  display: none;
}
.name {
  margin: 0;
  color: var(--color-primary-action);
  font-weight: 600;
  overflow-wrap: anywhere;
}
.host {
  margin: 0;
  color: var(--color-neutral-mid);
  font-size: 15px;
}
label {
  display: block;
  margin-bottom: 4px;
  color: var(--color-primary-dark);
  font-weight: 600;
}
textarea {
  display: block;
  width: 100%;
  min-height: 9em;
  margin: 0 0 16px;
  padding: 8px 10px;
  border: 1px solid var(--color-field-border);
  border-radius: 4px;
  background: #fff;
  color: var(--color-neutral-dark);
  font: 16px/1.5 var(--font-sans);
  resize: vertical;
}
.networks {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(150px, 1fr));
  gap: 8px;
  margin: 0;
  padding: 0;
  list-style: none;
}
.networks li[hidden] {
  display: none;
}
.network, .copy {
  all: initial;
  box-sizing: border-box;
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 8px;
  width: 100%;
  min-height: 44px;
  padding: 8px 14px;
  border: 1px solid var(--color-primary-action);
  border-radius: 4px;
  background: #fff;
  color: var(--color-primary-action);
  font: 16px/1.25 var(--font-sans);
  text-align: center;
  text-decoration: none;
  cursor: pointer;
}
.network svg {
  width: 1.25em;
  height: 1.25em;
  flex: none;
}
.status {
  margin: 12px 0 0;
  color: var(--color-primary-dark);
  font-size: 15px;
}
/* Until there's something to say, the line takes no room. It stays in
   place, so that what it says is still announced. */
.status:empty {
  margin: 0;
}
.footer {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  padding: 12px 20px calc(12px + env(safe-area-inset-bottom, 0px));
  border-top: 1px solid var(--color-linework);
  background: var(--color-primary-light);
}
.copy {
  width: auto;
}
.copy.primary {
  background: var(--color-primary-action);
  color: #fff;
}
.own:active, .network:active, .copy:active {
  background: var(--color-primary-action);
  color: #fff;
}
.copy.primary:active {
  background: var(--color-primary-action-dark);
  border-color: var(--color-primary-action-dark);
}
.close:active {
  background: var(--color-primary-light);
}
@media (hover: hover) {
  .own:hover, .network:hover, .copy:hover {
    background: var(--color-primary-action);
    color: #fff;
  }
  .copy.primary:hover {
    background: var(--color-primary-action-dark);
    border-color: var(--color-primary-action-dark);
  }
  .close:hover {
    background: var(--color-primary-light);
  }
}
:focus-visible {
  outline: var(--focus-ring);
  outline-offset: var(--focus-ring-offset);
}
textarea:focus-visible {
  outline-offset: 0;
}
`;

class ScistarterShare extends HTMLElement {
  constructor() {
    super();
    const root = this.attachShadow({ mode: "open" });
    root.innerHTML = `
<style>${STYLE}</style>
<slot><button type="button" class="own" aria-haspopup="dialog">${GENERATED.icons.share}<span>Share</span></button></slot>
<dialog aria-labelledby="heading">
  <div class="top">
    <h2 id="heading"></h2>
    <button type="button" class="close" aria-label="Close">${GENERATED.icons.close}</button>
  </div>
  <div class="body">
    <div class="subject">
      <img alt="">
      <div><p class="name"></p><p class="host"></p></div>
    </div>
    <label for="message">Suggested message</label>
    <textarea id="message" rows="6"></textarea>
    <ul class="networks">
      ${NETWORKS.map(
        (network) =>
          `<li${network.id === "instagram" ? " hidden" : ""}>${
            network.id === "instagram"
              ? `<button type="button" class="network" data-network="instagram">`
              : `<a class="network" data-network="${network.id}" target="_blank" rel="noopener">`
          }${GENERATED.marks[network.id]}<span>${network.name}</span>${
            network.id === "instagram" ? "</button>" : "</a>"
          }</li>`
      ).join("")}
    </ul>
    <p class="status" role="status" aria-live="polite"></p>
  </div>
  <div class="footer">
    <button type="button" class="copy primary" data-copy="copy-message">Copy message and link</button>
    <button type="button" class="copy" data-copy="copy-link">Copy link</button>
  </div>
</dialog>`;

    this.dialog = root.querySelector("dialog");
    this.message = root.querySelector("textarea");
    this.status = root.querySelector(".status");
    this.composed = "";

    root.querySelector("slot").addEventListener("click", () => this.open());
    root.querySelector(".close").addEventListener("click", () => this.dialog.close());
    // A click on the dimmed page around the dialog lands on the dialog
    // itself, which its contents otherwise cover.
    this.dialog.addEventListener("click", (event) => {
      if (event.target === this.dialog) this.dialog.close();
    });
    this.message.addEventListener("input", () => this.linkNetworks());
    root.querySelectorAll("[data-network]").forEach((control) => {
      control.addEventListener("click", (event) => this.share(control.dataset.network, event));
    });
    root.querySelectorAll("[data-copy]").forEach((control) => {
      control.addEventListener("click", () => this.copy(control.dataset.copy));
    });
  }

  // What's shared, as the attributes say now.
  subject() {
    // Each attribute as its words alone: a host's spaces and line breaks
    // (a name saved with a space after it, text pasted into WordPress) would
    // otherwise end up in the message.
    const words = (name) => (this.getAttribute(name) || "").replace(/\s+/g, " ").trim();
    const kind = ["event", "project", "page"].includes(words("kind")) ? words("kind") : "page";
    return {
      url: words("url") || location.href,
      name: words("name") || document.title.trim(),
      description: words("description"),
      image: words("image"),
      kind,
      when: words("when"),
      state: words("state"),
      handles: readHandles(this.getAttribute("handles")),
    };
  }

  // Whether the visitor has changed the suggested message.
  edited() {
    return this.message.value !== this.composed;
  }

  // Suggests the message for `network`, unless the visitor has written
  // their own.
  suggest(network) {
    if (this.edited()) return;
    const subject = this.subject();
    this.composed = compose(subject, mentionsOn(network, subject.handles));
    this.message.value = this.composed;
    this.linkNetworks();
  }

  // Points the network links at their share pages for the message as it
  // stands, so that each opens what the visitor sees.
  linkNetworks() {
    const { url } = this.subject();
    const root = this.shadowRoot;
    const room = X_LIMIT - 1 - X_ADDRESS;
    const text = cutAtWord(this.message.value, room);
    root.querySelector('[data-network="x"]').href =
      `https://x.com/intent/post?text=${encodeURIComponent(text)}&url=${encodeURIComponent(url)}`;
    root.querySelector('[data-network="facebook"]').href =
      `https://www.facebook.com/sharer/sharer.php?u=${encodeURIComponent(url)}`;
    root.querySelector('[data-network="linkedin"]').href =
      `https://www.linkedin.com/sharing/share-offsite/?url=${encodeURIComponent(url)}`;
  }

  open() {
    const subject = this.subject();
    const root = this.shadowRoot;
    root.getElementById("heading").textContent = `Share this ${subject.kind}`;
    root.querySelector(".name").textContent = subject.name;
    try {
      root.querySelector(".host").textContent = new URL(subject.url).host;
    } catch (e) {
      root.querySelector(".host").textContent = "";
    }
    const image = root.querySelector(".subject img");
    if (subject.image) image.src = subject.image;
    else image.removeAttribute("src");
    const instagram = offersInstagram();
    root.querySelector('[data-network="instagram"]').parentElement.hidden = !instagram;
    // The picture is fetched now, so that the share sheet can be opened
    // while the click that asks for it still counts as the visitor's:
    // some browsers refuse a share asked for after a wait.
    this.picture = null;
    if (instagram) {
      const asked = subject.image;
      imageAsFile(asked).then((file) => {
        if (this.subject().image === asked) this.picture = file;
      });
    }
    this.status.textContent = "";
    this.composed = "";
    this.message.value = "";
    this.suggest("x");
    this.dialog.showModal();
  }

  // Tells the page of a share or a copy.
  told(platform) {
    this.dispatchEvent(new CustomEvent("scistarter-share", { bubbles: true, composed: true, detail: { platform } }));
  }

  say(words) {
    this.status.textContent = "";
    // A fresh line, so that the same words said twice are announced twice.
    requestAnimationFrame(() => {
      this.status.textContent = words;
    });
  }

  async write(text) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch (e) {
      // Where the clipboard can't be written to directly, a selection can
      // still be copied.
      const field = document.createElement("textarea");
      field.value = text;
      field.setAttribute("readonly", "");
      field.style.cssText = "position:fixed;opacity:0;";
      this.dialog.append(field);
      field.select();
      let copied = false;
      try {
        copied = document.execCommand("copy");
      } catch (e) {}
      field.remove();
      return copied;
    }
  }

  async copy(what) {
    const { url } = this.subject();
    const text = what === "copy-message" ? `${this.message.value}\n\n${url}` : url;
    if (await this.write(text)) {
      this.say(what === "copy-message" ? "Message and link copied" : "Link copied");
      this.told(what);
    } else {
      this.say("Couldn't copy. Select the message and copy it yourself.");
    }
  }

  async share(network, event) {
    this.suggest(network);
    this.told(network);
    if (network === "x") return;
    if (network === "facebook" || network === "linkedin") {
      // The link opens on its own; the clipboard is written meanwhile.
      if (await this.write(this.message.value)) this.say("Message copied — paste it into your post");
      return;
    }

    // Instagram: the message and the address are copied to paste as the
    // caption, then the picture goes to the device's share sheet, which
    // lists Instagram where it's installed. A share that fails other than by
    // the visitor's own cancelling opens Instagram instead.
    event.preventDefault();
    const subject = this.subject();
    const payload = { text: this.message.value, url: subject.url };
    if (this.picture) payload.files = [this.picture];
    this.write(`${this.message.value}\n\n${subject.url}`).then((copied) => {
      if (copied) this.say("Message and link copied — paste them as your caption");
    });
    try {
      await navigator.share(payload);
    } catch (e) {
      if (!e || e.name !== "AbortError") {
        window.open("https://www.instagram.com/", "_blank", "noopener");
      }
    }
  }
}

if (!customElements.get("scistarter-share")) {
  customElements.define("scistarter-share", ScistarterShare);
}
