// The project form's own (src/project/form.rs), adding a project or editing
// one: its lists of rows (publications, investigators, resources), a
// resource's upload, and the countries it's open in. What it shares with the event form, the problems it
// tells as the person goes and what leaving it unsaved asks, is
// detail-form.js's, and the projects it links to are picked as the event
// form's are (related-picker.js); which parts show for which answers is its
// stylesheet's (`data-when`).
(function () {
  "use strict";

  var FORM = "form[data-project-form]";

  // A new key for a row: one past any the form has given, so that a row's
  // fields keep their names as others come and go.
  function nextKey(form) {
    var key = parseInt(form.dataset.nextKey, 10) || 1;
    form.dataset.nextKey = String(key + 1);
    return key;
  }

  // Rename what's keyed `[0]` in `root` (the blank row a template holds) for
  // `key`, in its controls' names and ids and what describes them: a name's
  // `list[0]`, and an id made from it, `list-0-` (`id_for`,
  // src/component/floating_field.rs).
  function rekey(root, list, key) {
    var rename = function (value) {
      return value
        .split(list + "[0]").join(list + "[" + key + "]")
        .split(list + "-0-").join(list + "-" + key + "-");
    };
    root.querySelectorAll("[name]").forEach(function (el) { el.name = rename(el.name); });
    root.querySelectorAll("[id]").forEach(function (el) { el.id = rename(el.id); });
    root.querySelectorAll("[for]").forEach(function (el) { el.htmlFor = rename(el.htmlFor); });
    root.querySelectorAll("[aria-describedby]").forEach(function (el) {
      el.setAttribute("aria-describedby", rename(el.getAttribute("aria-describedby")));
    });
  }

  // ---------------------------------------------------------------------
  // Rows

  function addRow(form, list) {
    var template = document.getElementById("project-row-" + list);
    var rows = form.querySelector('[data-row-list="' + list + '"]');
    if (!template || !rows) return;
    var row = template.content.firstElementChild.cloneNode(true);
    var key = nextKey(form);
    rekey(row, list, key);
    row.setAttribute("data-row", String(key));
    rows.appendChild(row);
    window.DetailForm.changed(form);
    var first = row.querySelector("input:not([type=hidden]):not([type=file]), select, textarea");
    if (first) first.focus();
  }

  function removeRow(form, row) {
    var list = row.closest("[data-row-list]");
    var add = list && form.querySelector('[data-add-row="' + list.getAttribute("data-row-list") + '"]');
    row.remove();
    window.DetailForm.changed(form);
    if (add) add.focus();
  }

  // ---------------------------------------------------------------------
  // A resource's upload, which fills in its link, and its name if it has
  // none. The server alone limits its size, and a refusal's reason is
  // shown as the row's status, in the problems' red.

  function upload(input) {
    var file = input.files && input.files[0];
    var row = input.closest("[data-row]");
    var form = input.form;
    var status = row.querySelector("[data-resource-status]");
    input.value = "";
    if (!file || !form) return;
    status.classList.remove("text-alert");
    status.textContent = "Uploading…";
    var body = new FormData();
    body.append("file", file);
    fetch("/-upload/file", { method: "POST", body: body, credentials: "same-origin" })
      .then(function (response) {
        if (response.ok) return response.json();
        return response.text().then(function (reason) {
          throw new Error(response.status === 400 && reason ? reason : "Upload failed");
        });
      })
      .then(function (data) {
        var url = row.querySelector('input[name$="[url]"]');
        var name = row.querySelector('input[name$="[name]"]');
        url.value = data.file_path;
        if (!name.value.trim()) name.value = file.name.replace(/\.[^.]*$/, "");
        status.textContent = "Uploaded ✓";
        window.DetailForm.changed(form);
      })
      .catch(function (err) {
        status.classList.add("text-alert");
        status.textContent = err.message || "Upload failed";
      });
  }

  // ---------------------------------------------------------------------
  // The countries it's open in (`CountryPicker`,
  // src/project/form/countries.rs): a combobox (js/combobox.js) whose pick
  // adds the country's chip, copied from the picker's template, and each
  // chip's × takes it off again. Backspace in an empty search takes off
  // the last.

  function countrySaid(picker, words) {
    var status = picker.querySelector("[data-country-status]");
    if (status) status.textContent = words;
  }

  function addCountry(option) {
    var picker = option.closest("[data-country-picker]");
    var chips = picker.querySelector("[data-country-chips]");
    var code = option.getAttribute("data-code");
    var name = option.getAttribute("data-name");
    if (!chips.querySelector('[data-country="' + code + '"]')) {
      var chip = picker.querySelector("template[data-country-chip]").content.firstElementChild.cloneNode(true);
      chip.setAttribute("data-country", code);
      chip.querySelector("[data-country-name]").textContent = name;
      chip.querySelector("input").value = code;
      chip.querySelector("[data-remove-country]").setAttribute("aria-label", "Remove " + name);
      chips.appendChild(chip);
      chips.hidden = false;
      window.DetailForm.changed(picker.closest("form"));
    }
    var query = picker.querySelector("[data-country-query]");
    query.value = "";
    query.focus();
    countrySaid(picker, "Added " + name);
  }

  function removeCountry(chip) {
    var picker = chip.closest("[data-country-picker]");
    var chips = picker.querySelector("[data-country-chips]");
    var name = chip.querySelector("[data-country-name]").textContent;
    chip.remove();
    chips.hidden = !chips.querySelector("[data-country]");
    window.DetailForm.changed(picker.closest("form"));
    picker.querySelector("[data-country-query]").focus();
    countrySaid(picker, "Removed " + name);
  }

  document.addEventListener("ss:pick", function (e) {
    if (e.target.closest && e.target.closest("[data-country-picker]")) addCountry(e.target);
  });

  document.addEventListener("keydown", function (e) {
    if (e.key !== "Backspace" || !e.target.matches || !e.target.matches("[data-country-query]") || e.target.value) return;
    var last = e.target.closest("[data-country-picker]").querySelector("[data-country]:last-child");
    if (last) removeCountry(last);
  });

  // ---------------------------------------------------------------------
  // Setting up

  document.addEventListener("click", function (e) {
    var form = e.target.closest && e.target.closest(FORM);
    if (!form) return;
    var target;
    if ((target = e.target.closest("[data-add-row]"))) {
      addRow(form, target.getAttribute("data-add-row"));
    } else if ((target = e.target.closest("[data-remove-row]"))) {
      removeRow(form, target.closest("[data-row]"));
    } else if ((target = e.target.closest("[data-remove-country]"))) {
      removeCountry(target.closest("[data-country]"));
    }
  });

  document.addEventListener("change", function (e) {
    if (e.target.matches && e.target.matches(FORM + " [data-resource-upload]")) upload(e.target);
  });
})();
