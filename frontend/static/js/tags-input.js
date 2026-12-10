// Shared tag-pill widget for the add forms. The selected set lives in the
// browser (the entity isn't created yet) in the hidden `.tags-value` input,
// in the order the tags were given; autocomplete suggestions come from the
// server via HTMX. Pills get a stable hash-based color, as orrery's
// (`add_tags`, detail/form.js there). Adding or removing a tag is a change
// to the form (`ss:changed`, js/detail-form.js). Auto-inits every
// [data-tag-input].
(function () {
  // A tag in the one form it's stored in: without surrounding space and the
  // `#` people write for a hashtag, lowercased; the same rule as
  // `normalize_tag` in common::message::user, so the pills show the tags as
  // they'll be saved.
  function normalize(tag) {
    var bare = String(tag || "").trim();
    while (bare.charAt(0) === "#") bare = bare.slice(1);
    while (bare.charAt(bare.length - 1) === "#") bare = bare.slice(0, -1);
    return bare.toLowerCase();
  }

  function hue(s) {
    var h = 0;
    for (var i = 0; i < s.length; i++) { h = (h * 31 + s.charCodeAt(i)) >>> 0; }
    return h % 360;
  }

  function init(root) {
    if (root.__tagInputInit) return;
    root.__tagInputInit = true;

    var hidden = root.querySelector(".tags-value");
    var pillsEl = root.querySelector(".tag-pills");
    var input = root.querySelector(".tag-input");
    var suggestions = root.querySelector(".tag-suggestions");
    var status = root.querySelector("[data-tag-status]");
    if (!hidden || !pillsEl || !input) return;

    var tags = hidden.value.split(",").map(function (t) { return t.trim(); }).filter(Boolean);

    function announce(text) {
      if (status) status.textContent = text;
    }

    function render() {
      pillsEl.innerHTML = "";
      tags.forEach(function (t) {
        var pill = document.createElement("li");
        pill.className = "tag-pill";
        // Dark enough that white text reads at 4.5:1 or better whatever the hue
        // (yellows are the lightest).
        pill.style.backgroundColor = "hsl(" + hue(t) + ", 70%, 28%)";
        pill.appendChild(document.createTextNode(t));
        var x = document.createElement("button");
        x.type = "button";
        x.className = "tag-pill-remove";
        x.textContent = "×";
        x.setAttribute("aria-label", "Remove tag " + t);
        x.addEventListener("click", function () {
          tags = tags.filter(function (other) { return other !== t; });
          render();
          changed();
          announce("Removed tag " + t);
          // The button is gone; carry on from the tag input.
          input.focus();
        });
        pill.appendChild(x);
        pillsEl.appendChild(pill);
      });
      pillsEl.hidden = !tags.length;
      hidden.value = tags.join(",");
    }

    // The tags are part of what the form would save.
    function changed() {
      root.dispatchEvent(new CustomEvent("ss:changed", { bubbles: true }));
    }

    // Adds each of `words` the set doesn't have yet, and says which.
    function addAll(words) {
      var added = [];
      words.forEach(function (tag) {
        tag = normalize(tag);
        if (tag && tags.indexOf(tag) === -1 && added.indexOf(tag) === -1) added.push(tag);
      });
      tags = tags.concat(added);
      if (suggestions) suggestions.innerHTML = "";
      render();
      if (added.length) changed();
      if (added.length === 1) announce("Added tag " + added[0]);
      else if (added.length > 1) announce("Added tags " + added.join(", "));
    }

    function add(tag) {
      input.value = "";
      addAll([tag]);
      // A picked suggestion button is gone; carry on from the tag input.
      input.focus();
    }

    input.addEventListener("keydown", function (e) {
      if (e.key === "Enter") { e.preventDefault(); add(input.value); }
    });
    // A comma ends a tag, typed or pasted: tags are saved comma-separated,
    // so no tag can hold one. What follows the last comma is still being
    // typed.
    input.addEventListener("input", function () {
      if (input.value.indexOf(",") < 0) return;
      var parts = input.value.split(",");
      input.value = parts.pop().replace(/^\s+/, "");
      addAll(parts);
    });
    // A pasted list is taken as finished: every tag in it is added, the
    // last one too.
    input.addEventListener("paste", function (e) {
      var text = (e.clipboardData || window.clipboardData).getData("text");
      if (text.indexOf(",") < 0) return;
      e.preventDefault();
      var value = input.value.slice(0, input.selectionStart) + text + input.value.slice(input.selectionEnd);
      input.value = "";
      addAll(value.split(","));
    });
    if (suggestions) {
      suggestions.addEventListener("click", function (e) {
        var btn = e.target.closest(".tag-suggestion");
        if (btn) add(btn.getAttribute("data-tag"));
      });
    }

    render();
  }

  function initAll() {
    document.querySelectorAll("[data-tag-input]").forEach(init);
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", initAll);
  } else {
    initAll();
  }
  // Swapped-in content, such as a form an edit's save shows again, once it's
  // in the page.
  document.addEventListener("htmx:after:process", function (e) {
    if (e.target && e.target.querySelectorAll) {
      e.target.querySelectorAll("[data-tag-input]").forEach(init);
    }
  });
})();
