// What the event and project forms (src/event/form.rs, src/project/form.rs)
// share, adding a page or editing one: the problems they tell as the person
// goes, and what leaving one unsaved asks. Each form (`data-detail-form`, in
// its shell, `data-form-shell`) is set up as it arrives, the first time and
// whenever a submission made with htmx swaps the form back in. What a form
// has of its own is its own script's (event-form.js, project-form.js), which
// tells this one of changes it makes itself (`DetailForm.changed`); so do the
// parts that fill in a form's fields (the `ss:changed` event).
//
// A problem is about a field: the controls it marks are those that declare
// they show its problems (`data-problem-for`), or, where none does, the
// controls named for it (`topics` marks `topics[]`). The same rule says which
// field a control is. A problem is told under its field, in the element
// holding the field's first control and its problems (`data-problem-holder`,
// its problems in `data-problems`), and a refused submission counts the fields
// still marked above the submit button (`data-submit-problem`,
// `SubmitProblem` in src/component/floating_field.rs).
//
// The server says everything that's wrong with the form; what's told is what's
// wrong with the fields the person has visited or skipped. While anything is
// wrong the submit button is held: it looks it, and, pressed, tells everything
// there is to put right instead of submitting. It's never disabled for it, or
// it couldn't say why.
(function () {
  "use strict";

  var PROBLEM = /-problem$/;
  var FORM = "form[data-detail-form]";
  var HOLDER = "[data-problem-holder]";
  var PROBLEMS = "[data-problems]";
  var TOLD = PROBLEMS + " > .field-problem, .field-problem[data-loose]";
  var COUNT = "[data-submit-problem][data-many]";
  var SUBMIT = ".add-form-submit";
  var HELD = "add-form-submit-held";

  // How long after the last change to a field, in milliseconds, it's visited
  // without being left: long enough not to interrupt someone typing.
  var PAUSE = 1500;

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

  // The field `control` is, as a problem names it.
  function fieldOf(control) {
    return control.getAttribute("data-problem-for") || (control.name || "").replace(/\[\]$/, "");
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

  // What's wrong, as the server tells it: `el`, the element telling it, and
  // the fields it's about, the one it's told under first.
  function problemOf(el) {
    return { el: el, fields: (el.getAttribute("data-for") || "").split(/\s+/).filter(Boolean) };
  }

  // Whether `control` can be seen: it's asked, and not in a closed section.
  function seen(control) {
    return control.getClientRects().length > 0 && !control.closest("details:not([open])");
  }

  // The controls of `form` that are part of a field.
  function fieldControls(form) {
    return Array.prototype.filter.call(form.elements, function (control) {
      return /^(INPUT|SELECT|TEXTAREA)$/.test(control.tagName) && control.type !== "hidden" &&
        fieldOf(control) && !control.matches(":disabled");
    });
  }

  // A function to the part of `form` that is the field of one of its
  // controls: the element holding its problems or, when that holds other
  // fields' too (a date/time row), the control itself.
  function partsOf(form) {
    var held = new Map();
    fieldControls(form).forEach(function (control) {
      var holder = control.closest(HOLDER);
      if (!holder) return;
      if (!held.has(holder)) held.set(holder, new Set());
      held.get(holder).add(fieldOf(control));
    });
    return function (control) {
      var holder = control.closest(HOLDER);
      return holder && held.has(holder) && held.get(holder).size === 1 ? holder : control;
    };
  }

  function openAround(control) {
    for (var section = control.closest("details"); section; section = section.parentElement.closest("details")) {
      section.open = true;
    }
  }

  // ---------------------------------------------------------------------
  // Problems, told as the person goes

  // The fields visited are kept as their controls, which stay the same as the
  // form's rows are renumbered.
  function isVisited(form, field) {
    return controlsFor(form, field).some(function (control) { return form.visited.has(control); });
  }

  // From its first visit on, a field's problem is told whenever it has one.
  function visit(form, fields) {
    var unvisited = fields.filter(function (field) { return !isVisited(form, field); });
    if (!unvisited.length) return;
    unvisited.forEach(function (field) {
      controlsFor(form, field).forEach(function (control) { form.visited.add(control); });
    });
    if (form.checked === contents(form)) show(form);
    else checkSoon(form);
  }

  function contents(form) {
    return new URLSearchParams(new FormData(form)).toString();
  }

  // The problems to tell. An image on its way isn't missing.
  function toTell(form) {
    return form.problems.filter(function (problem) {
      return !form.uploading.has(problem.fields[0]) && problem.fields.some(function (field) {
        return isVisited(form, field);
      });
    });
  }

  // Tell the problems there are to tell, each under its field, in place of
  // those told, mark the controls they're about, and count them. Nothing new
  // is told while the pointer is down: what it's on would move, and wouldn't
  // be clicked.
  function show(form) {
    form.waiting = form === pressed;
    if (form.waiting) return;
    var telling = toTell(form);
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
    telling.forEach(function (problem) {
      var control = problem.fields.length && controlFor(form, problem.fields[0]);
      if (!control) return;
      var told = problem.el.cloneNode(true);
      var region = problemsFor(control);
      if (region) {
        region.appendChild(told);
      } else {
        // A field with nowhere of its own to tell it: under the control.
        told.setAttribute("data-loose", "");
        (control.closest(".pill-field") || control).insertAdjacentElement("afterend", told);
      }
      problem.fields.forEach(function (field, i) {
        marked.add(field);
        controlsFor(form, field).forEach(function (each) {
          each.setAttribute("aria-invalid", "true");
          // Read with the field it's told under.
          if (i === 0) {
            var described = each.getAttribute("aria-describedby");
            each.setAttribute("aria-describedby", described ? told.id + " " + described : told.id);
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

  // While anything is wrong, the submit button is held, and how much is left
  // to do is said beside it in the server's `words` (`LeftToDo`,
  // src/component/floating_field.rs).
  function hold(form, held, words) {
    form.held = held;
    var button = form.querySelector(SUBMIT);
    if (button) button.classList.toggle(HELD, held);
    var line = form.querySelector("[data-left-to-do]");
    // Said again only when it changes.
    if (line && line.textContent !== words) line.textContent = words;
    var way = form.querySelector("[data-show-problems]");
    if (way) way.hidden = !held;
  }

  // Ask the server what's wrong with the form as it now stands; done once
  // that's known and told, or couldn't be learned. Asked again while an
  // answer is coming, the last answer is the one told. A check that can't be
  // made holds nothing back, since the server checks the submission itself.
  // A form just refused keeps the problems it was refused over (`telling`
  // false), which the check may not find.
  function check(form, telling) {
    clearTimeout(form.checkTimer);
    if (!form.isConnected) return Promise.resolve();
    var asked = (form.asked || 0) + 1;
    form.asked = asked;
    var checking = contents(form);
    form.checking = fetch(form.getAttribute("data-check"), {
      method: "POST",
      headers: { "Content-Type": "application/x-www-form-urlencoded" },
      body: checking,
      credentials: "same-origin"
    }).then(function (response) {
      if (!response.ok) throw new Error(response.status);
      return response.text();
    }).catch(function () {
      return null;
    }).then(function (html) {
      if (!form.isConnected) return undefined;
      if (form.asked !== asked) return form.checking;
      if (html === null) {
        form.checked = null;
        hold(form, false, "");
        return undefined;
      }
      var template = document.createElement("template");
      template.innerHTML = html.trim();
      var found = Array.prototype.map.call(template.content.querySelectorAll(".field-problem"), problemOf);
      hold(form, found.length > 0, template.content.querySelector("[data-left-to-do]").textContent);
      if (telling) {
        form.checked = checking;
        form.problems = found;
        show(form);
      }
      return undefined;
    });
    return form.checking;
  }

  // Take the person to `field`, opening what it's in; whether it's there to
  // be taken to.
  function goTo(form, field) {
    var controls = controlsFor(form, field).filter(function (control) { return !control.matches(":disabled"); });
    controls.forEach(function (control) { if (!seen(control)) openAround(control); });
    var control = controls.filter(seen)[0];
    if (!control) return false;
    control.focus({ preventScroll: true });
    control.scrollIntoView({ block: "center" });
    return true;
  }

  // Tell everything there is to put right, and take the person to the first
  // of it. Answers whether there's none to take them to, and so nothing here
  // to keep the form from the server.
  function showEverything(form) {
    var known = form.checked !== null && form.checked === contents(form) ? Promise.resolve() : check(form, true);
    return known.then(function () {
      if (!form.held) return true;
      visit(form, form.problems.map(function (problem) { return problem.fields[0]; }));
      show(form);
      return !form.problems.some(function (problem) { return goTo(form, problem.fields[0]); });
    });
  }

  // The held submit button, pressed (or Enter, in a field): the form is
  // checked as it now is, and submitted after all if nothing's wrong.
  function pressHeld(form, button) {
    if (form.pressing) return;
    form.pressing = true;
    showEverything(form).then(function (clear) {
      form.pressing = false;
      if (clear && form.isConnected) form.requestSubmit(button);
    });
  }

  // Going to any part of the form skips the fields before it that weren't
  // visited, of those that can be seen.
  function reached(form, target) {
    var partOf = partsOf(form);
    var going = target.form === form ? fieldOf(target) : "";
    var skipped = new Set();
    fieldControls(form).forEach(function (control) {
      var field = fieldOf(control);
      if (field === going || skipped.has(field)) return;
      if (!(control.compareDocumentPosition(target) & Node.DOCUMENT_POSITION_FOLLOWING)) return;
      if (seen(control) && !partOf(control).contains(target)) skipped.add(field);
    });
    visit(form, Array.from(skipped));
  }

  // A pause in changing a field visits it, without its being left; but not
  // in a search, whose results are being read, nor for a file, which is still
  // to be uploaded.
  function paused(form, control) {
    clearTimeout(form.pauseTimer);
    if (!fieldOf(control) || control.matches("[role=combobox], [type=search], [type=file]")) return;
    form.pauseTimer = setTimeout(function () {
      if (form.isConnected && control.isConnected) visit(form, [fieldOf(control)]);
    }, PAUSE);
  }

  // The form the pointer is pressed in, until the press's click. Not on a
  // list of answers, which opens over the page and may keep the pointer's
  // release to itself. A touch moves focus out of the field being typed in
  // only once the finger lifts, just before the click: what that tells
  // waits for the click too, or the button tapped would move from under it
  // and the click go elsewhere. A press no click follows (a drag) lets go
  // after a moment.
  var pressed = null;
  var pressTimer = null;
  var CLICK_WAIT = 500;

  document.addEventListener("pointerdown", function (e) {
    if (pressed) released();
    var form = e.target.closest && e.target.closest(FORM);
    pressed = form && !e.target.closest("select") ? form : null;
  }, true);

  function released() {
    clearTimeout(pressTimer);
    var form = pressed;
    pressed = null;
    if (!form) return;
    // Once the click has been. What's changed by it is checked, and told then.
    setTimeout(function () {
      if (form.waiting && form.isConnected && form.checked === contents(form)) show(form);
    }, 0);
  }
  document.addEventListener("pointerup", function () {
    if (!pressed) return;
    clearTimeout(pressTimer);
    pressTimer = setTimeout(released, CLICK_WAIT);
  }, true);
  document.addEventListener("pointercancel", released, true);
  // Before the click below, which may tell what's wrong itself.
  document.addEventListener("click", released, true);

  // A press on the held submit button doesn't submit. Caught on its way
  // down, before anything else is done with it.
  document.addEventListener("click", function (e) {
    var form = e.target.closest && e.target.closest(FORM);
    if (!form) return;
    // A click is going there, too: not every browser focuses a button or a
    // radio button it's clicked on.
    var on = e.target.closest("a, button, input, select, textarea, summary");
    if (on) reached(form, on);
    var submit = e.target.closest(SUBMIT);
    if (submit && form.held) {
      e.preventDefault();
      pressHeld(form, submit);
    } else if (e.target.closest("[data-show-problems]")) {
      showEverything(form);
    }
  }, true);

  document.addEventListener("focusin", function (e) {
    var form = e.target.closest && e.target.closest(FORM);
    if (form && form.dataset.detailFormReady) reached(form, e.target);
  });

  // An upload, on its way and arrived (or failed), which swaps in what's
  // asked about it.
  document.addEventListener("htmx:before:request", function (e) {
    var form = isUpload(e.target) && e.target.form;
    if (!isForm(form)) return;
    form.uploading.add(fieldOf(e.target));
    show(form);
  });
  document.addEventListener("htmx:finally:request", function (e) {
    var form = isUpload(e.target) && e.target.form;
    if (!isForm(form)) return;
    form.uploading.delete(fieldOf(e.target));
    checkSoon(form);
  });

  function isUpload(control) {
    return !!(control && control.matches && control.matches("input[type=file]"));
  }

  function checkSoon(form) {
    clearTimeout(form.checkTimer);
    form.checkTimer = setTimeout(function () { check(form, true); }, 250);
  }

  // ---------------------------------------------------------------------
  // Leaving unsaved

  function changed(form) {
    form.dataset.dirty = "1";
    var saved = shellOf(form).querySelector("[data-saved-notice]");
    if (saved) saved.remove();
    checkSoon(form);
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
  // The description's rewrite (src/rewrite.rs)

  function rewriteOffer(form) {
    return form.querySelector("[data-rewrite]");
  }

  // The description the offer is to rewrite.
  function rewriteField(form) {
    var offer = rewriteOffer(form);
    return offer && document.getElementById(offer.getAttribute("data-rewrite"));
  }

  function rewriteSays(form, text) {
    rewriteOffer(form).querySelector("[data-rewrite-status]").textContent = text;
  }

  // Replace the description with one that's easier to understand. What was
  // there can be put back until it's typed in again.
  function rewrite(form) {
    var offer = rewriteOffer(form);
    var field = rewriteField(form);
    var go = offer.querySelector("[data-rewrite-go]");
    if (go.getAttribute("aria-disabled") === "true") return;
    var before = field.value;
    if (!before.trim()) {
      rewriteSays(form, offer.getAttribute("data-rewrite-blank"));
      field.focus();
      return;
    }
    go.setAttribute("aria-disabled", "true");
    field.readOnly = true;
    rewriteSays(form, "Rewriting…");
    fetch(offer.getAttribute("data-rewrite-url"), {
      method: "POST",
      credentials: "same-origin",
      body: new URLSearchParams({ kind: offer.getAttribute("data-rewrite-kind"), description: before })
    }).then(function (response) {
      return response.json();
    }).catch(function () {
      return {};
    }).then(function (data) {
      go.removeAttribute("aria-disabled");
      field.readOnly = false;
      if (!data.rewritten) {
        rewriteSays(form, data.problem || offer.getAttribute("data-rewrite-failed"));
        return;
      }
      form.beforeRewrite = before;
      field.value = data.rewritten;
      offer.querySelector("[data-rewrite-undo]").hidden = false;
      rewriteSays(form, "Rewritten. Check that it’s still correct before you submit.");
      changed(form);
    });
  }

  function undoRewrite(form) {
    if (form.beforeRewrite === undefined) return;
    var field = rewriteField(form);
    field.value = form.beforeRewrite;
    keepRewrite(form);
    rewriteSays(form, "Your own words are back.");
    field.focus();
    changed(form);
  }

  // The rewrite is the person's own from here on: there's no taking it back.
  function keepRewrite(form) {
    if (form.beforeRewrite === undefined) return;
    delete form.beforeRewrite;
    rewriteOffer(form).querySelector("[data-rewrite-undo]").hidden = true;
    rewriteSays(form, "");
  }

  document.addEventListener("click", function (e) {
    var button = e.target.closest && e.target.closest("[data-rewrite-go], [data-rewrite-undo]");
    var form = button && button.closest(FORM);
    if (!form) return;
    if (button.hasAttribute("data-rewrite-go")) rewrite(form);
    else undoRewrite(form);
  });

  // ---------------------------------------------------------------------
  // Setting up

  function init(form) {
    if (form.dataset.detailFormReady) return;
    form.dataset.detailFormReady = "1";

    // A refused submission marks what it was refused over, which a closed
    // section would hide, and takes the person to the first of it; and every
    // field it told about counts as visited, so that a problem goes once it's
    // fixed.
    form.visited = new Set();
    form.uploading = new Set();
    form.checked = null;
    form.held = false;
    form.querySelectorAll('[aria-invalid="true"]').forEach(openAround);
    form.problems = Array.prototype.map.call(form.querySelectorAll(TOLD), problemOf);
    form.problems.forEach(function (problem) {
      if (!problem.fields.length) return;
      controlsFor(form, problem.fields[0]).forEach(function (control) { form.visited.add(control); });
    });
    var shell = shellOf(form);
    var refused = form.problems.length > 0 || !!(shell && shell.querySelector("[data-submit-problem]"));
    if (refused) {
      // What was refused is still unsaved.
      form.dataset.dirty = "1";
      goToFirst(form);
    }

    sizeImage(shellOf(form));
    var offer = form.querySelector("[data-rewrite]");
    if (offer) offer.hidden = false;
    // Once the form's own script has set it up too.
    form.checkTimer = setTimeout(function () { check(form, !refused); }, 250);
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

  // ---------------------------------------------------------------------
  // Who it's for (site/audience_question.stpl.html). What's shown for which
  // answer is the stylesheet's (add-form.css, `data-when`).

  // Choosing a specific audience moves on to the first field it shows:
  // which audiences, where they're offered, else who they are.
  function audienceLimited(form) {
    var first = form.querySelector('[data-audience] [data-when="limited"] :is(input, select, textarea)') ||
      form.elements.limited_to;
    if (first) requestAnimationFrame(function () { first.focus(); });
  }

  // "All ages", or a minimum age, chosen ticks the age groups it stands for
  // (`data-from`, the age each starts at), so that asking them one by one
  // starts from it.
  function audienceAges(form, value) {
    if (value === "chosen") return;
    var from = value === "all" ? -Infinity : parseInt(value, 10);
    if (isNaN(from)) return;
    form.querySelectorAll('input[name="audience[]"][data-from]').forEach(function (box) {
      box.checked = parseInt(box.dataset.from, 10) >= from;
    });
  }

  function edited(e) {
    var form = e.target.form;
    if (!isForm(form) || !e.isTrusted) return;
    changed(form);
    if (e.type === "input" && e.target === rewriteField(form)) keepRewrite(form);
    if (e.type === "change" && e.target.name === "limited" && e.target.value === "limited") audienceLimited(form);
    if (e.type === "change" && e.target.name === "ages") audienceAges(form, e.target.value);
    paused(form, e.target);
  }
  document.addEventListener("input", edited);
  document.addEventListener("change", edited);

  // A part of the form has filled in its fields itself.
  document.addEventListener("ss:changed", function (e) {
    var form = e.target.closest(FORM);
    if (form) changed(form);
  });

  // Focus leaving a field visits it. Moving between the parts of one field (a
  // radio to its neighbour, say) isn't leaving it, and nor is switching to
  // another window or tab, which returns to the field.
  document.addEventListener("focusout", function (e) {
    var form = e.target.form;
    if (!isForm(form) || !document.hasFocus() || fieldControls(form).indexOf(e.target) < 0) return;
    var next = e.relatedTarget;
    if (next && partsOf(form)(e.target).contains(next)) return;
    if (next && next.form === form && fieldOf(next) === fieldOf(e.target)) return;
    visit(form, [fieldOf(e.target)]);
  });

  document.addEventListener("submit", function (e) {
    if (!isForm(e.target)) return;
    clearTimeout(e.target.checkTimer);
    e.target.checking = Promise.resolve();
    e.target.asked = (e.target.asked || 0) + 1;
    e.target.dataset.submitting = "1";
  });

  // A submission htmx couldn't make, or the server failed, leaves the form as
  // it was, unsaved.
  function unsubmitted(e) {
    var form = e.target && e.target.closest && e.target.closest(FORM);
    if (!form) return;
    delete form.dataset.submitting;
    checkSoon(form);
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
    if (!e.target) return;
    initAll(e.target);
    // A field swapped into a form (an uploaded image's address) changes it.
    var form = e.target.closest && e.target.closest(FORM);
    if (form && form !== e.target && form.dataset.detailFormReady) checkSoon(form);
  });

  window.DetailForm = {
    // The form's been changed by its own script, not by typing.
    changed: changed
  };
})();
