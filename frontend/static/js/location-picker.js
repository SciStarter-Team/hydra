// Shared location section for the add forms: an "in person or virtual?"
// toggle of radio buttons, a Geoapify-backed place type-ahead (via
// /add/place-search, and /add/places-near for the visitor's own location),
// and the conditionally revealed region editor. Shows only the fields for
// the selected mode, and tells the rest of the form which mode that is (the
// bubbling `ss:location-mode` event); disabled fieldsets keep their controls out of the
// submission. A fieldset's data-mode lists the modes it serves; "anywhere"
// (in person, wherever each participant is) has no pane of its own. "region" and
// "anywhere" aren't on the toggle: they are kinds of in person, chosen under it
// (an event's "Where does it take place?" answers, `data-mode-choice`) or by
// links (a project's way to a region and back, `data-mode-link`), and the In
// person radio, still checked, submits them.
// The place type-ahead is its own part ([data-place-picker]), which the
// project form asks without the rest. Auto-inits every [data-location-picker]
// and [data-place-picker].
(function () {
  function init(root) {
    if (root.__locationPickerInit) return;
    root.__locationPickerInit = true;

    var radios = root.querySelectorAll('input[name="location_mode"]');
    var inPerson = root.querySelector("input[data-in-person]");

    function currentMode() {
      var checked = root.querySelector('input[name="location_mode"]:checked');
      return checked ? checked.value : "";
    }

    // Region and anywhere are kinds of in person: the In person radio stays
    // checked, submitting them.
    function setMode(mode) {
      if (mode === "in_person" || mode === "region" || mode === "anywhere") {
        if (!inPerson) return;
        inPerson.value = mode;
        inPerson.checked = true;
      } else {
        radios.forEach(function (radio) {
          if (radio.value === mode) radio.checked = true;
        });
      }
      apply();
    }

    function apply() {
      var mode = currentMode();
      root.querySelectorAll(".location-fields").forEach(function (fs) {
        var active = fs.getAttribute("data-mode").split(" ").indexOf(mode) >= 0;
        fs.hidden = !active;
        fs.disabled = !active;
      });
      // The answer to where an in-person event takes place is the mode;
      // another mode leaves it as it was, for when In person is chosen again.
      if (inPerson && mode === inPerson.value) {
        root.querySelectorAll("input[data-mode-choice]").forEach(function (choice) {
          choice.checked = choice.value === mode;
        });
      }
      // A control shown in only the modes it lists.
      root.querySelectorAll("[data-only-mode]").forEach(function (el) {
        el.hidden = el.getAttribute("data-only-mode").split(" ").indexOf(mode) < 0;
      });
      // The URL and location-note fields apply to every mode, but a
      // project's stay out of the way until the in-person-or-virtual
      // question is answered.
      var common = root.querySelector("[data-location-common]");
      if (common) common.hidden = mode === "" && !common.hasAttribute("data-shown-unanswered");
      var note = root.querySelector(".location-note");
      // An event's location note is offered once it's held in person; an
      // online event has none, and the server drops one anyway.
      if (note && note.hasAttribute("data-in-person-note")) note.hidden = mode === "" || mode === "online";
      applyUrlText(mode);
      root.dispatchEvent(new CustomEvent("ss:location-mode", { bubbles: true, detail: { mode: mode } }));
    }

    // A project's link/URL field is present in every mode; for one joined
    // online it is the join link, and required.
    var urlField = root.querySelector("[data-url-field]");
    function applyUrlText(mode) {
      if (!urlField) return;
      var online = mode === "online";
      var label = urlField.querySelector(".url-label");
      var help = urlField.querySelector(".url-help");
      var mark = urlField.querySelector(".url-required");
      var input = urlField.querySelector('input[name="url"]');
      if (label) label.textContent = urlField.getAttribute(online ? "data-online-label" : "data-default-label");
      if (help) help.textContent = urlField.getAttribute(online ? "data-online-help" : "data-default-help");
      if (mark) mark.hidden = !online;
      if (input) input.required = online;
    }

    // Choosing In person on the toggle means the kind of in person answered
    // under it (an event's "Where does it take place?", which keeps its
    // answer while another mode is chosen); without one, a single place.
    radios.forEach(function (radio) {
      radio.addEventListener("change", function () {
        if (radio === inPerson) {
          var kind = root.querySelector("input[data-mode-choice]:checked");
          inPerson.value = kind ? kind.value : "in_person";
        }
        apply();
      });
    });

    // An event's "Where does it take place?" answers, and a project's
    // "Happens across a wider area?" and "Back to a single place" links,
    // switch between the kinds of in person.
    root.querySelectorAll("input[data-mode-choice]").forEach(function (choice) {
      choice.addEventListener("change", function () {
        if (choice.checked) setMode(choice.value);
      });
    });
    root.querySelectorAll("[data-mode-link]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        setMode(btn.getAttribute("data-mode-link"));
      });
    });

    apply();
  }

  // --- Place type-ahead -----------------------------------------------------
  // Each [data-place-picker]: the event form's place, in its location
  // section, and the project form's.
  // Debounced queries to /add/place-search; each suggestion brings its
  // place, and picking one copies its structured components into the
  // address fields (kept behind the details disclosure for corrections),
  // pinning the coordinates in the hidden latitude/longitude inputs.
  function initPlaceSearch(root) {
    var wrap = root.querySelector("[data-place-search]");
    if (!wrap) return;
    var input = wrap.querySelector('input[type="search"]');
    var dropdown = wrap.querySelector("[data-place-dropdown]");
    var list = wrap.querySelector("[data-place-results]");
    var note = wrap.querySelector("[data-place-note]");
    var credit = wrap.querySelector("[data-place-credit]");
    if (!input || !dropdown || !list) return;

    var fields = {
      location_name: root.querySelector('input[name="location_name"]'),
      address: root.querySelector('input[name="address"]'),
      city: root.querySelector('input[name="city"]'),
      state: root.querySelector('input[name="state"]'),
      zip: root.querySelector('input[name="zip"]'),
      country: root.querySelector('input[name="country"]'),
      latitude: root.querySelector('input[name="latitude"]'),
      longitude: root.querySelector('input[name="longitude"]'),
    };
    var status = wrap.querySelector("[data-place-status]");
    var locateButton = wrap.querySelector("[data-locate]");
    var locateProblem = wrap.querySelector("[data-locate-problem]");
    var summary = root.querySelector("[data-place-summary]");
    var summaryAction = root.querySelector("[data-place-summary-action]");
    var timer = null;
    var seq = 0;
    // The options on offer, and which one the arrow keys have reached (-1:
    // none; typing stays in the input either way). Each is a place
    // suggestion, except the last, `{ typed: "..." }`, which uses the words
    // typed as the venue name, as orrery's forms use them.
    var current = [];
    var active = -1;

    function announce(text) {
      if (status) status.textContent = text;
    }

    // Tell the form that its fields have been filled in by a choice rather
    // than by typing (js/detail-form.js listens).
    function changed() {
      root.dispatchEvent(new CustomEvent("ss:changed", { bubbles: true }));
    }

    // One-line rendering of the structured address, shown on the collapsed
    // disclosure so a picked place can be checked without opening it, with the
    // disclosure's link then reading "Edit". The only copy of this rule: the
    // values are unsubmitted form input, so the server renders the plain label
    // and this fills it in.
    function syncSummary() {
      if (!summary) return;
      var value = function (key) {
        return fields[key] && fields[key].value.trim() ? fields[key].value.trim() : "";
      };
      var region = [value("state"), value("zip")].filter(Boolean).join(" ");
      var place = [value("address"), value("city"), region, value("country")]
        .filter(Boolean)
        .join(", ");
      var line = [value("location_name"), place].filter(Boolean).join(" \u00b7 ");
      summary.textContent = line;
      summary.hidden = !line;
      if (summaryAction) summaryAction.textContent = line ? "Edit" : "Venue & address details";
    }

    function setNote(text) {
      if (!note) return;
      note.textContent = text;
      note.hidden = !text;
    }

    function close() {
      dropdown.hidden = true;
      list.innerHTML = "";
      setNote("");
      current = [];
      active = -1;
      input.setAttribute("aria-expanded", "false");
      input.removeAttribute("aria-activedescendant");
    }

    // Whether the list is open to choose from: not while it only says what
    // it's waiting for.
    function listed() {
      return !dropdown.hidden && list.childElementCount > 0;
    }

    // Opens the list empty, saying what it's waiting for.
    function waiting(text) {
      list.innerHTML = "";
      current = [];
      active = -1;
      input.removeAttribute("aria-activedescendant");
      setNote(text);
      if (credit) credit.hidden = true;
      dropdown.hidden = false;
    }

    // Move the arrow-key highlight; the input keeps focus and names the
    // highlighted option through aria-activedescendant.
    function setActive(index) {
      var options = list.querySelectorAll('[role="option"]');
      if (!options.length) return;
      active = (index + options.length) % options.length;
      options.forEach(function (option, i) {
        option.setAttribute("aria-selected", i === active ? "true" : "false");
      });
      input.setAttribute("aria-activedescendant", options[active].id);
      options[active].scrollIntoView({ block: "nearest" });
    }

    // Takes the picked suggestion, which brings its place.
    function pick(s) {
      var label = s.context ? s.name + ", " + s.context : s.name;
      input.value = label;
      close();
      showLocateProblem("");
      found(s, label);
    }

    // Copies the place found for `label` into the address fields and pins
    // its coordinates.
    function found(s, label) {
      if (fields.location_name) fields.location_name.value = s.location_name;
      if (fields.address) fields.address.value = s.address;
      if (fields.city) fields.city.value = s.city;
      if (fields.state) fields.state.value = s.state;
      if (fields.zip) fields.zip.value = s.zip;
      if (fields.country) fields.country.value = s.country;
      if (fields.latitude) fields.latitude.value = s.latitude;
      if (fields.longitude) fields.longitude.value = s.longitude;
      syncSummary();
      announce("Selected " + label);
      changed();
      // A picked venue pinpoints its time zone; forms with time-zone fields
      // (the event form) listen and default any untouched selects. Regions
      // and virtual events get no inference — a region may span zones.
      if (s.timezone) {
        root.dispatchEvent(new CustomEvent("ss:place-timezone", {
          bubbles: true,
          detail: { timezone: s.timezone },
        }));
      }
      // The geocoder doesn't know every place's postcode; one reverse lookup
      // fills it in, unless the visitor has typed one in the meantime.
      if (!s.zip && fields.zip) {
        fetch("/add/zip-lookup?lat=" + s.latitude + "&lon=" + s.longitude, { headers: { Accept: "application/json" } })
          .then(function (r) { return r.ok ? r.json() : null; })
          .then(function (data) {
            if (data && data.zip && !fields.zip.value) {
              fields.zip.value = data.zip;
              syncSummary();
            }
          })
          .catch(function () {});
      }
    }

    // Use the words typed, for a place the search doesn't know, as the
    // venue name: the other components and the coordinates are cleared,
    // since they belonged to whatever was there before (the save geocodes the
    // address), and the details open for the rest to be filled in.
    function useTyped(words) {
      ["location_name", "address", "city", "state", "zip", "country", "latitude", "longitude"].forEach(function (key) {
        if (fields[key]) fields[key].value = key === "location_name" ? words : "";
      });
      syncSummary();
      close();
      var details = root.querySelector(".place-details");
      if (details) details.open = true;
      announce("Using " + words + " as the venue name; the address details are open below");
      changed();
    }

    function choose(option) {
      if (option.typed !== undefined) {
        useTyped(option.typed);
      } else {
        pick(option);
      }
    }

    function option(id, name, contextText, onChoose) {
      var li = document.createElement("li");
      li.setAttribute("role", "option");
      li.setAttribute("aria-selected", "false");
      li.id = id;
      var label = document.createElement("span");
      label.className = "place-name";
      label.textContent = name;
      li.appendChild(label);
      if (contextText) {
        var context = document.createElement("span");
        context.className = "place-context";
        context.textContent = contextText;
        li.appendChild(context);
      }
      // Keep focus in the input while the pointer picks.
      li.addEventListener("mousedown", function (e) { e.preventDefault(); });
      li.addEventListener("click", onChoose);
      return li;
    }

    // Once a search answers, the list always ends with the option to use the
    // words typed, found places or not, under `noteText` when there's
    // something to say of them. The places around the visitor, found with
    // nothing typed, have no such option. Geoapify and its data are credited
    // under the places found.
    function render(suggestions, words, noteText) {
      list.innerHTML = "";
      setNote(noteText || "");
      if (credit) credit.hidden = !suggestions.length;
      var offerTyped = words.trim() !== "";
      current = offerTyped ? suggestions.concat([{ typed: words }]) : suggestions.slice();
      active = -1;
      input.removeAttribute("aria-activedescendant");
      suggestions.forEach(function (s, i) {
        // The kind ("City", "County") is often the only difference between
        // same-named places, so it leads the context line.
        var contextText = [s.kind, s.context].filter(Boolean).join(" · ");
        list.appendChild(option(list.id + "-" + i, s.name, contextText, function () { pick(s); }));
      });
      if (offerTyped) {
        var last = option(list.id + "-" + suggestions.length,
          "Use \u201c" + words + "\u201d as the venue name", "Then fill in its address below",
          function () { useTyped(words); });
        last.classList.add("place-typed");
        list.appendChild(last);
      }
      dropdown.hidden = false;
      input.setAttribute("aria-expanded", "true");
      if (!offerTyped) {
        announce(suggestions.length === 1
          ? "1 place near you; use the arrow keys to choose it"
          : suggestions.length + " places near you; use the arrow keys to choose one");
        return;
      }
      announce(suggestions.length === 0
        ? "No places found; press Enter to use what you typed as the venue name"
        : suggestions.length === 1
          ? "1 place found; use the arrow keys to choose it, or to use what you typed"
          : suggestions.length + " places found; use the arrow keys to choose one, or to use what you typed");
    }

    // Searches for what's typed. Until the first answer comes, the list
    // says it's searching; a later search leaves the places already listed
    // there until its own come. A search that fails says so, and still
    // offers the words typed.
    function search() {
      var q = input.value.trim();
      if (q.length < 3) {
        close();
        return;
      }
      var mine = ++seq;
      if (!listed()) waiting("Searching\u2026");
      fetch("/add/place-search?q=" + encodeURIComponent(q), { headers: { Accept: "application/json" } })
        .then(function (r) {
          if (!r.ok) throw new Error("search failed");
          return r.json();
        })
        .then(function (suggestions) {
          if (mine === seq) render(suggestions || [], q);
        })
        .catch(function () {
          if (mine !== seq) return;
          render([], q, "The place search isn\u2019t answering just now.");
          announce("The place search isn\u2019t answering just now; press Enter to use what you typed as the venue name");
        });
    }

    // Typing supersedes a search of the places around the visitor still
    // under way, and what it said about the last one.
    input.addEventListener("input", function () {
      ++seq;
      locating(false);
      showLocateProblem("");
      clearTimeout(timer);
      timer = setTimeout(search, 300);
    });

    // The places around the visitor, for an event added from its venue, as
    // Facebook's location button finds them: listed as the search lists the
    // places it finds, with focus in the search so the arrow keys choose
    // among them. Offered where the browser can say where the visitor is.
    function locating(on) {
      if (locateButton) locateButton.disabled = on;
    }
    function showLocateProblem(text) {
      if (!locateProblem) return;
      locateProblem.textContent = text;
      locateProblem.hidden = !text;
    }
    function locate() {
      clearTimeout(timer);
      showLocateProblem("");
      locating(true);
      waiting("Finding places near you\u2026");
      announce("Finding places near you");
      var mine = ++seq;
      var failed = function (text) {
        if (mine !== seq) return;
        close();
        locating(false);
        showLocateProblem(text);
        announce(text);
      };
      navigator.geolocation.getCurrentPosition(function (position) {
        if (mine !== seq) return;
        var c = position.coords;
        fetch("/add/places-near?lat=" + c.latitude + "&lon=" + c.longitude, { headers: { Accept: "application/json" } })
          .then(function (r) {
            if (!r.ok) throw new Error("lookup failed");
            return r.json();
          })
          .then(function (suggestions) {
            if (mine !== seq) return;
            if (!suggestions || !suggestions.length) {
              failed("No places were found near you. Search for the place instead.");
              return;
            }
            locating(false);
            render(suggestions, "");
            input.focus();
          })
          .catch(function () {
            failed("Places near you couldn\u2019t be found just now. Search for the place instead.");
          });
      }, function () {
        failed("Your browser didn\u2019t share your location. Search for the place instead.");
      }, { timeout: 15000, maximumAge: 60000 });
    }
    if (locateButton && navigator.geolocation) {
      locateButton.hidden = false;
      locateButton.addEventListener("click", locate);
    }
    input.addEventListener("keydown", function (e) {
      var open = listed() && current.length > 0;
      if (e.key === "ArrowDown" && open) {
        e.preventDefault();
        setActive(active + 1);
      } else if (e.key === "ArrowUp" && open) {
        e.preventDefault();
        setActive(active - 1);
      } else if (e.key === "Enter") {
        // Enter never submits the form from here; it chooses the highlighted
        // option, or the first when none is highlighted.
        e.preventDefault();
        if (open) choose(current[active >= 0 ? active : 0]);
      } else if (e.key === "Escape" && open) {
        e.preventDefault();
        close();
      }
    });
    document.addEventListener("click", function (e) {
      if (!wrap.contains(e.target)) close();
    });

    // A hand-corrected address may no longer match the picked coordinates;
    // clear them so the server geocodes the corrected address instead.
    ["address", "city", "state", "zip", "country"].forEach(function (key) {
      if (!fields[key]) return;
      fields[key].addEventListener("input", function () {
        if (fields.latitude) fields.latitude.value = "";
        if (fields.longitude) fields.longitude.value = "";
      });
    });

    // Hand-editing any component rewrites the summary line too.
    ["location_name", "address", "city", "state", "zip", "country"].forEach(function (key) {
      if (!fields[key]) return;
      fields[key].addEventListener("input", syncSummary);
    });

    // A re-rendered form (a validation error, say) arrives with the fields
    // already filled, so state the line before anyone touches anything.
    syncSummary();
  }

  function initPlaceSearchOnce(root) {
    if (root.__placeSearchInit) return;
    root.__placeSearchInit = true;
    initPlaceSearch(root);
  }

  function initWithin(scope) {
    if (scope.matches && scope.matches("[data-location-picker]")) init(scope);
    scope.querySelectorAll("[data-location-picker]").forEach(init);
    if (scope.matches && scope.matches("[data-place-picker]")) initPlaceSearchOnce(scope);
    scope.querySelectorAll("[data-place-picker]").forEach(initPlaceSearchOnce);
  }

  function initAll() {
    initWithin(document);
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", initAll);
  } else {
    initAll();
  }
  // Swapped in later, as the event page's location editor is: htmx fires
  // this on each root of the new content once it's in the page.
  document.addEventListener("htmx:after:process", function (e) {
    if (!e.target || !e.target.querySelectorAll) return;
    initWithin(e.target);
  });
})();
