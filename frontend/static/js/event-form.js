// The event form's own (src/event/form.rs), adding an event or editing one:
// its date/time rows, and the guidance that follows where it's held. What it
// shares with the project form, the problems it tells as the person goes and
// what leaving it unsaved asks, is detail-form.js's. Each form on the page is
// set up as it arrives, the first time and whenever a submission made with
// htmx swaps the form back in.
(function () {
  "use strict";

  function isEventForm(form) {
    return !!(form && form.matches && form.matches("form[data-event-form]"));
  }

  // ---------------------------------------------------------------------
  // Dates

  var PROBLEM = /-problem$/;

  function pad(n) { return (n < 10 ? "0" : "") + n; }
  function isoDate(d) { return d.getFullYear() + "-" + pad(d.getMonth() + 1) + "-" + pad(d.getDate()); }

  // Events are added ahead of time, so a date the event happens on starts
  // from today (the visitor's today; the server checks again in the
  // event's own zone). A saved date left as it was may have passed, and is
  // kept: its row is held to today only once it's typed over.
  var DATES = 'input[name$="[begin_date]"], input[name$="[end_date]"], input[name$="[repeat_until]"]';
  function holdToToday(row) {
    var today = isoDate(new Date());
    row.querySelectorAll(DATES).forEach(function (input) { input.min = today; });
    var dated = row.matches("[data-date-row]") ? [row] : row.querySelectorAll("[data-date-row]");
    dated.forEach(function (dateRow) {
      dateRow.dataset.heldToToday = "";
      boundRepeat(dateRow);
    });
  }
  // A date (its `[data-date-row]`) repeats until a day after it starts
  // (`Repetition::occurrences`, src/event/repeat.rs): the picker offers
  // none before. Without a start date to go by, it's held as the row's
  // other dates are.
  function boundRepeat(row) {
    var until = row.querySelector('input[name$="[repeat_until]"]');
    var begin = row.querySelector('input[name$="[begin_date]"]');
    if (!until || !begin) return;
    var value = begin.value.trim();
    var day = /^\d{4}-\d{2}-\d{2}$/.test(value) ? new Date(value + "T00:00:00Z") : null;
    if (day && !isNaN(day)) {
      day.setUTCDate(day.getUTCDate() + 1);
      until.min = day.toISOString().slice(0, 10);
    } else {
      until.min = "heldToToday" in row.dataset ? isoDate(new Date()) : "";
    }
  }
  function holdNewRows(root) {
    root.querySelectorAll("[data-date-row]:not([data-stored-begin])").forEach(holdToToday);
  }

  // Keep the rows numbered contiguously (instances[0], instances[1], ...),
  // in their controls' names and the ids of their help, along with the
  // "Event date and time 2" names assistive software gives each row and its
  // remove button, and hide the remove button when only one row remains.
  function renumber(form) {
    var rows = form.querySelectorAll(".instance-row");
    rows.forEach(function (row, i) {
      var numbered = function (value) {
        return value.replace(/instances\[\d+\]/g, "instances[" + i + "]");
      };
      row.querySelectorAll("[name]").forEach(function (el) { el.name = numbered(el.name); });
      // A problem's message keeps the id it was told under, which the
      // controls it's about are described by.
      row.querySelectorAll("[id]:not(.field-problem)").forEach(function (el) { el.id = numbered(el.id); });
      row.querySelectorAll("[aria-describedby]").forEach(function (el) {
        var ids = el.getAttribute("aria-describedby").split(/\s+/).map(function (id) {
          return PROBLEM.test(id) ? id : numbered(id);
        });
        el.setAttribute("aria-describedby", ids.join(" "));
      });
      var legend = row.querySelector(".instance-legend");
      if (legend) legend.textContent = "Event date and time " + (i + 1);
      var remove = row.querySelector(".remove-instance");
      if (remove) {
        remove.hidden = rows.length === 1;
        remove.setAttribute("aria-label", "Remove date and time " + (i + 1));
      }
    });
  }

  function addRow(form) {
    var container = form.querySelector("#instances");
    var clone = container.querySelector(".instance-row").cloneNode(true);
    window.DateRows.blank(clone);
    clone.querySelectorAll('input[type="hidden"][name$="[stored]"]').forEach(function (el) { el.remove(); });
    container.appendChild(clone);
    window.DateRows.ensureTz(clone.querySelector("select.tz-select"));
    holdToToday(clone);
    renumber(form);
    window.DetailForm.changed(form);
    clone.querySelector('input[name$="[begin_date]"]').focus();
  }

  function removeRow(form, row) {
    if (form.querySelectorAll(".instance-row").length < 2) return;
    row.remove();
    renumber(form);
    window.DetailForm.changed(form);
    form.querySelector("#add-instance").focus();
  }

  // ---------------------------------------------------------------------
  // Setting up

  function init(form) {
    if (form.dataset.eventFormReady) return;
    form.dataset.eventFormReady = "1";

    holdNewRows(form);

    // A new event's form proposes today at the next full hour.
    if (!form.hasAttribute("data-editing")) {
      var first = form.querySelector(".instance-row");
      var date = first.querySelector('input[name$="[begin_date]"]');
      var time = first.querySelector('input[name$="[begin_time]"]');
      if (!date.value && !time.value) {
        var start = new Date();
        start.setHours(start.getHours() + 1, 0, 0, 0);
        date.value = isoDate(start);
        time.value = pad(start.getHours()) + ":00";
      }
    }

    form.querySelectorAll("[data-date-row]").forEach(boundRepeat);
    renumber(form);

    // The guidance says what a virtual event needs.
    form.addEventListener("ss:location-mode", function (e) {
      form.querySelectorAll("[data-online-only]").forEach(function (part) {
        part.hidden = e.detail.mode !== "online";
      });
    });
  }

  function initAll(root) {
    if (isEventForm(root)) init(root);
    if (root.querySelectorAll) root.querySelectorAll("form[data-event-form]").forEach(init);
  }

  // A word beside the publish switch chooses what it says, whichever way
  // the switch is: the switch itself is what flips, and says so as it
  // would if it were clicked. The form's changed by its script, which
  // detail-form.js is told.
  function choosePublish(form, published) {
    var control = form.querySelector('[data-publish-switch] input[name="publish"]');
    if (!control || control.checked === published) return;
    control.checked = published;
    control.dispatchEvent(new Event("change", { bubbles: true }));
    window.DetailForm.changed(form);
  }

  document.addEventListener("click", function (e) {
    var form = e.target.closest && e.target.closest("form[data-event-form]");
    if (!form) return;
    var word = e.target.closest("[data-publish-word]");
    if (e.target.closest("#add-instance")) {
      addRow(form);
    } else if (e.target.closest(".remove-instance")) {
      removeRow(form, e.target.closest(".instance-row"));
    } else if (word) {
      choosePublish(form, word.getAttribute("data-publish-word") === "on");
    }
  });

  // The publish switch's word in force is the one shown bold.
  document.addEventListener("change", function (e) {
    var control = e.target;
    if (!control.matches || !control.matches("form[data-event-form] [data-publish-switch] input[name=\"publish\"]")) return;
    control.closest("[data-publish-switch]").querySelectorAll("[data-publish-word]").forEach(function (word) {
      word.classList.toggle("publish-switch-word-on", (word.getAttribute("data-publish-word") === "on") === control.checked);
    });
  });

  // A saved date typed over is a new date, held to today; a start date
  // changed moves where its repetition may end.
  function edited(e) {
    if (!isEventForm(e.target.form) || !e.isTrusted) return;
    var row = e.target.closest("[data-date-row][data-stored-begin]");
    if (row) holdToToday(row);
    if (e.target.matches('input[name$="[begin_date]"]')) {
      var dated = e.target.closest("[data-date-row]");
      if (dated) boundRepeat(dated);
    }
  }
  document.addEventListener("input", edited);
  document.addEventListener("change", edited);

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", function () { initAll(document); });
  } else {
    initAll(document);
  }
  // Fired on each root of swapped-in content once it's in the page.
  document.addEventListener("htmx:after:process", function (e) {
    if (e.target) initAll(e.target);
  });
})();
