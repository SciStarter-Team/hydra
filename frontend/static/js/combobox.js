/* A search whose options the server sends as HTML: a combobox over a
   listbox, as orrery's forms have them. The related-project pickers
   (templates/site/project_related_picker.stpl.html) and the region search
   (templates/site/region_editor.stpl.html) are each one.

     [data-combobox]                   around the two, and nothing else
       input[data-combobox-query]      role="combobox", aria-controls the list
       [data-combobox-options]         role="listbox", filled by the search

   The search fills the list with `role="option"` items, each with its own
   id, and the list hides itself while it's empty (add-form.css). The arrow
   keys move through the options, Enter or a click picks one, and Escape,
   or a click anywhere else, closes them; Enter never submits the form.
   Picking one dispatches `ss:pick` on it, bubbling, for whoever owns the
   search to act on before the options close. A search that fails offers
   nothing. */
(function () {
  "use strict";

  function query(box) {
    return box.querySelector("[data-combobox-query]");
  }

  function options(box) {
    return box.querySelectorAll('[data-combobox-options] [role="option"]');
  }

  function activeIndex(box) {
    var found = -1;
    options(box).forEach(function (option, i) {
      if (option.getAttribute("aria-selected") === "true") found = i;
    });
    return found;
  }

  function activate(box, index) {
    var input = query(box);
    options(box).forEach(function (option, i) {
      option.setAttribute("aria-selected", i === index ? "true" : "false");
      if (i === index) {
        input.setAttribute("aria-activedescendant", option.id);
        option.scrollIntoView({ block: "nearest" });
      }
    });
  }

  // Whether there are options to show, as the search says it.
  function opened(box) {
    var input = query(box);
    input.setAttribute("aria-expanded", options(box).length ? "true" : "false");
    input.removeAttribute("aria-activedescendant");
  }

  function close(box) {
    box.querySelector("[data-combobox-options]").textContent = "";
    // And what it said of a search that found nothing.
    var nothing = box.querySelector("[data-combobox-nothing]");
    if (nothing) nothing.hidden = true;
    opened(box);
  }

  function pick(box, option) {
    option.dispatchEvent(new CustomEvent("ss:pick", { bubbles: true }));
    close(box);
  }

  document.addEventListener("keydown", function (e) {
    if (!e.target.matches || !e.target.matches("[data-combobox-query]")) return;
    var box = e.target.closest("[data-combobox]");
    if (!box) return;
    var count = options(box).length;
    if (e.key === "Enter") {
      e.preventDefault();
      if (count) pick(box, options(box)[Math.max(activeIndex(box), 0)]);
    } else if ((e.key === "ArrowDown" || e.key === "ArrowUp") && count) {
      e.preventDefault();
      var step = e.key === "ArrowDown" ? 1 : count - 1;
      activate(box, (activeIndex(box) + step + count) % count);
    } else if (e.key === "Escape" && count) {
      e.preventDefault();
      close(box);
    }
  });

  // An option pressed keeps the focus in the search.
  document.addEventListener("mousedown", function (e) {
    if (e.target.closest && e.target.closest('[data-combobox-options] [role="option"]')) e.preventDefault();
  });

  document.addEventListener("click", function (e) {
    var option = e.target.closest && e.target.closest('[data-combobox-options] [role="option"]');
    var box = option && option.closest("[data-combobox]");
    if (box) {
      pick(box, option);
      return;
    }
    // A click anywhere but a search closes its options.
    document.querySelectorAll("[data-combobox]").forEach(function (box) {
      if (!box.contains(e.target) && options(box).length) close(box);
    });
  });

  function boxOf(input) {
    return input && input.matches && input.matches("[data-combobox-query]") ? input.closest("[data-combobox]") : null;
  }

  // What the search found is in.
  document.addEventListener("htmx:after:swap", function (e) {
    var box = boxOf(e.target);
    if (box) opened(box);
  });

  // A search that failed offers nothing: htmx would put the failure's page
  // among the options (it swaps every status but 204 and 304).
  function failed(e) {
    var box = boxOf(e.target);
    if (!box) return;
    var ctx = e.detail && e.detail.ctx;
    if (ctx) ctx.swap = "none";
    close(box);
  }
  document.addEventListener("htmx:response:error", failed);
  document.addEventListener("htmx:error", failed);
})();
