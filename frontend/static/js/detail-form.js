// What the event and project forms (src/event/form.rs, src/project/form.rs)
// share, adding a page or editing one: the problems they tell as the person
// goes, and what leaving one unsaved asks. Each form (`data-detail-form`, in
// its shell, `data-form-shell`) is set up as it arrives, the first time and
// whenever a submission made with htmx swaps the form back in. What a form
// has of its own is its own script's (event-form.js, project-form.js), which
// tells this one of changes it makes itself (`DetailForm.changed`) and asks it
// to check the form again (`DetailForm.check`).
//
// A problem is about a field: the controls it marks are those that declare
// they show its problems (`data-problem-for`), or, where none does, the
// controls named for it (`topics` marks `topics[]`). The same rule says which
// field a control is, for the fields the person has left. A problem is told
// under its field, in the element holding the field's first control and its
// problems (`data-problem-holder`, its problems in `data-problems`), and a
// refused submission counts the fields still marked above the submit button
// (`data-submit-problem`, `SubmitProblem` in src/component/floating_field.rs).
(function () {
  "use strict";

  var PROBLEM = /-problem$/;
  var FORM = "form[data-detail-form]";
  var HOLDER = "[data-problem-holder]";
  var PROBLEMS = "[data-problems]";
  var TOLD = PROBLEMS + " > .field-problem, .field-problem[data-loose]";
  var COUNT = "[data-submit-problem][data-many]";

  function isForm(form) {
    return !!(form && form.matches && form.matches(FORM));
  }

  function shellOf(form) {
    return form.closest("[data-form-shell]");
  }

  // The count of fields a refused submission left to fix, while it's shown.
  function countOf(form) {
    var shell = shellOf(form);
    return shell && shell.querySelector(COUNT);
  }

  // Whether the form is telling problems.
  function telling(form) {
    return !!(form.querySelector(TOLD) || countOf(form));
  }

  // The field `control` is, as a problem names it.
  function fieldOf(control) {
    return control.getAttribute("data-problem-for") || control.name.replace(/\[\]$/, "");
  }

  // The controls a problem about `field` marks.
  function controlsFor(form, field) {
    var declared = form.querySelectorAll('[data-problem-for="' + CSS.escape(field) + '"]');
    if (declared.length) return Array.prototype.slice.call(declared);
    return Array.prototype.filter.call(form.elements, function (control) {
      return control.name && !control.hasAttribute("data-problem-for") && fieldOf(control) === field;
    });
  }

  // The control a problem about `field` is told under: its first, of
  // those in use where only one of them is asked.
  function controlFor(form, field) {
    var controls = controlsFor(form, field);
    return controls.filter(function (control) { return !control.matches(":disabled"); })[0] || controls[0];
  }

  // Where problems told under `control` go: the problems of the element
  // holding it, and not those of a field held within that.
  function problemsFor(control) {
    var holder = control.closest(HOLDER);
    if (!holder) return null;
    return Array.prototype.find.call(holder.querySelectorAll(PROBLEMS), function (region) {
      return region.closest(HOLDER) === holder;
    }) || null;
  }

  function openAround(control) {
    for (var section = control.closest("details"); section; section = section.parentElement.closest("details")) {
      section.open = true;
    }
  }

  // ---------------------------------------------------------------------
  // Problems, told as the person goes

  // Tell `fresh`, the problems the server answered (none when nothing is
  // wrong), each under its field, in place of those told, mark the controls
  // they're about, and count them.
  function show(form, fresh) {
    form.querySelectorAll(PROBLEMS).forEach(function (region) { region.textContent = ""; });
    form.querySelectorAll(".field-problem[data-loose]").forEach(function (loose) { loose.remove(); });
    form.querySelectorAll("[aria-invalid]").forEach(function (el) { el.removeAttribute("aria-invalid"); });
    form.querySelectorAll("[aria-describedby]").forEach(function (el) {
      var kept = el.getAttribute("aria-describedby").split(/\s+/).filter(function (id) {
        return id && !PROBLEM.test(id);
      });
      if (kept.length) el.setAttribute("aria-describedby", kept.join(" "));
      else el.removeAttribute("aria-describedby");
    });

    var marked = new Set();
    fresh.forEach(function (problem) {
      var fields = (problem.getAttribute("data-for") || "").split(/\s+/).filter(Boolean);
      var control = fields.length && controlFor(form, fields[0]);
      if (!control) return;
      var region = problemsFor(control);
      if (region) {
        region.appendChild(problem);
      } else {
        // A field with nowhere of its own to tell it: under the control.
        problem.setAttribute("data-loose", "");
        (control.closest(".pill-field") || control).insertAdjacentElement("afterend", problem);
      }
      fields.forEach(function (field, i) {
        marked.add(field);
        controlsFor(form, field).forEach(function (each) {
          each.setAttribute("aria-invalid", "true");
          // Read with the field it's told under.
          if (i === 0) {
            var described = each.getAttribute("aria-describedby");
            each.setAttribute("aria-describedby", described ? problem.id + " " + described : problem.id);
          }
        });
      });
    });
    count(form, marked.size);
  }

  // The refused submission's count of fields still to fix, as they're put
  // right; gone once they all are.
  function count(form, marked) {
    var line = countOf(form);
    if (!line) return;
    if (!marked) {
      line.remove();
      return;
    }
    line.textContent = marked === 1
      ? line.getAttribute("data-one")
      : line.getAttribute("data-many").replace("{n}", marked);
  }

  // Take the person to a refused submission's first problem, in the order of
  // the page, whose problem is read with it; or, when it was the submission
  // as a whole that failed, to what says so.
  function goToFirst(form) {
    var first = Array.prototype.find.call(form.querySelectorAll('[aria-invalid="true"]'), function (control) {
      return !control.matches(":disabled") && control.getClientRects().length;
    });
    var shell = shellOf(form);
    var target = first || (shell && shell.querySelector("[data-submit-problem]"));
    if (!target) return;
    target.focus({ preventScroll: true });
    target.scrollIntoView({ block: "center" });
  }

  // Ask the server what's wrong with the fields the person has left, as the
  // form now stands. Asked again while an answer is coming, the last answer
  // is the one shown.
  function check(form) {
    if (!form.left || !form.left.size) return;
    var asked = (form.asked || 0) + 1;
    form.asked = asked;
    var query = new URLSearchParams();
    form.left.forEach(function (field) { query.append("left[]", field); });
    fetch(form.getAttribute("data-check") + "?" + query.toString(), {
      method: "POST",
      headers: { "Content-Type": "application/x-www-form-urlencoded" },
      body: new URLSearchParams(new FormData(form)),
      credentials: "same-origin"
    }).then(function (response) {
      if (!response.ok) throw new Error(response.status);
      return response.text();
    }).then(function (html) {
      if (form.asked !== asked || !form.isConnected) return;
      var template = document.createElement("template");
      template.innerHTML = html.trim();
      show(form, Array.prototype.slice.call(template.content.querySelectorAll(".field-problem")));
    }).catch(function () {
      // Unanswered, the form is checked again when it's submitted.
    });
  }

  function checkSoon(form) {
    clearTimeout(form.checkTimer);
    form.checkTimer = setTimeout(function () { check(form); }, 250);
  }

  // ---------------------------------------------------------------------
  // Leaving unsaved

  function changed(form) {
    form.dataset.dirty = "1";
    var saved = shellOf(form).querySelector("[data-saved-notice]");
    if (saved) saved.remove();
  }

  var LEAVE = "Leave without saving your changes?";

  window.addEventListener("beforeunload", function (e) {
    var form = document.querySelector(FORM + "[data-dirty]:not([data-submitting])");
    if (!form) return;
    e.preventDefault();
    e.returnValue = LEAVE;
  });

  // ---------------------------------------------------------------------
  // The image

  // How wide an image has to be to look sharp on every screen, as the
  // image's guidance says.
  var SHARP_WIDTH = 1200;

  // An image too narrow to look sharp is said to be; it's still the image,
  // as asked. Whatever the preview shows, saved, uploaded or linked, is
  // sized as it loads.
  function sizeImage(shell) {
    var note = shell.querySelector("[data-image-small]");
    if (!note) return;
    var img = shell.querySelector("#add-image-preview img");
    var width = img && img.complete ? img.naturalWidth : 0;
    var small = width > 0 && width < SHARP_WIDTH;
    note.textContent = small
      ? "This image is " + width + " \u00d7 " + img.naturalHeight + " pixels, so it will look blurry on larger screens."
      : "";
    note.hidden = !small;
  }

  // An image's load doesn't bubble, so it's caught on its way down.
  document.addEventListener("load", function (e) {
    var shell = e.target.closest && e.target.closest("#add-image-preview") && e.target.closest("[data-form-shell]");
    if (shell) sizeImage(shell);
  }, true);

  // ---------------------------------------------------------------------
  // Setting up

  function init(form) {
    if (form.dataset.detailFormReady) return;
    form.dataset.detailFormReady = "1";

    // A refused submission marks what it was refused over, which a closed
    // section would hide, and takes the person to the first of it; and every
    // field it told about counts as left, so that a problem goes once it's
    // fixed.
    form.left = new Set();
    form.querySelectorAll('[aria-invalid="true"]').forEach(openAround);
    form.querySelectorAll(TOLD).forEach(function (problem) {
      (problem.getAttribute("data-for") || "").split(/\s+/).filter(Boolean).forEach(function (field) {
        form.left.add(field);
      });
    });
    var shell = shellOf(form);
    if (form.left.size || (shell && shell.querySelector("[data-submit-problem]"))) {
      // What was refused is still unsaved.
      form.dataset.dirty = "1";
      goToFirst(form);
    }

    sizeImage(shellOf(form));
  }

  function initAll(root) {
    if (isForm(root)) init(root);
    if (root.querySelectorAll) root.querySelectorAll(FORM).forEach(init);
  }

  // Going back with changes unsaved asks first.
  document.addEventListener("click", function (e) {
    var discard = e.target.closest && e.target.closest("[data-discard]");
    if (!discard) return;
    var shell = discard.closest("[data-form-shell]");
    var unsaved = shell && shell.querySelector(FORM + "[data-dirty]");
    if (unsaved && !window.confirm(LEAVE)) {
      e.preventDefault();
    } else if (unsaved) {
      unsaved.dataset.submitting = "1";
    }
  });

  function edited(e) {
    var form = e.target.form;
    if (!isForm(form) || !e.isTrusted) return;
    changed(form);
    // Picking an answer is done with it.
    if (e.type === "change" && e.target.name && /^(checkbox|radio|select-one|select-multiple|file)$/.test(e.target.type)) {
      form.left.add(fieldOf(e.target));
    }
    if (telling(form) || e.type === "change") checkSoon(form);
  }
  document.addEventListener("input", edited);
  document.addEventListener("change", edited);

  document.addEventListener("focusout", function (e) {
    var form = e.target.form;
    if (!isForm(form) || !e.target.name || e.target.type === "hidden") return;
    // Still within the same field (a radio to its neighbour, say).
    var next = e.relatedTarget;
    if (next && next.form === form && next.name && fieldOf(next) === fieldOf(e.target)) return;
    form.left.add(fieldOf(e.target));
    checkSoon(form);
  });

  document.addEventListener("submit", function (e) {
    if (!isForm(e.target)) return;
    clearTimeout(e.target.checkTimer);
    e.target.asked = (e.target.asked || 0) + 1;
    e.target.dataset.submitting = "1";
  });

  // A submission htmx couldn't make, or the server failed, leaves the form as
  // it was, unsaved.
  function unsubmitted(e) {
    var form = e.target && e.target.closest && e.target.closest(FORM);
    if (form) delete form.dataset.submitting;
  }
  document.addEventListener("htmx:error", unsubmitted);
  document.addEventListener("htmx:response:error", unsubmitted);

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", function () { initAll(document); });
  } else {
    initAll(document);
  }
  // Fired on each root of swapped-in content once it's in the page.
  document.addEventListener("htmx:after:process", function (e) {
    if (e.target) initAll(e.target);
  });

  window.DetailForm = {
    // The form's been changed by its own script, not by typing.
    changed: changed,
    // Check the form again, as it now stands.
    check: check
  };
})();
