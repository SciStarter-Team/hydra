// The project form's own (src/project/form.rs), adding a project or editing
// one: its lists of rows (publications, investigators, resources), a
// resource's upload, and the related projects picked. What it shares with the
// event form, the problems it tells as the person goes and what leaving it
// unsaved asks, is detail-form.js's; which parts show for which answers is
// its stylesheet's (`data-when`).
(function () {
  "use strict";

  var FORM = "form[data-project-form]";

  // The largest resource orrery's form uploads, as its server takes it.
  var RESOURCE_LIMIT = 1.5 * 1024 * 1024;
  var RESOURCE_TOO_LARGE = "Upload a file of 1.5 MB or less, or enter its link instead.";

  // A new key for a row or a related project: one past any the form has
  // given, so that a row's fields keep their names as others come and go.
  function nextKey(form) {
    var key = parseInt(form.dataset.nextKey, 10) || 1;
    form.dataset.nextKey = String(key + 1);
    return key;
  }

  // Rename what's keyed `[0]` in `root` (the blank row a template holds) for
  // `key`, in its controls' names and ids and what describes them.
  function rekey(root, list, key) {
    var blank = list + "[0]";
    var keyed = list + "[" + key + "]";
    var rename = function (value) { return value.split(blank).join(keyed); };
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
    window.DetailForm.check(form);
  }

  // ---------------------------------------------------------------------
  // A resource's upload, which fills in its link, and its name if it has
  // none.

  function upload(input) {
    var file = input.files && input.files[0];
    var row = input.closest("[data-row]");
    var form = input.form;
    var status = row.querySelector("[data-resource-status]");
    input.value = "";
    if (!file || !form) return;
    if (file.size > RESOURCE_LIMIT) {
      status.textContent = RESOURCE_TOO_LARGE;
      return;
    }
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
        window.DetailForm.check(form);
      })
      .catch(function (err) {
        status.textContent = err.message || "Upload failed";
      });
  }

  // ---------------------------------------------------------------------
  // Related projects

  function said(picker, text) {
    var status = picker.querySelector("[data-related-status]");
    if (status) status.textContent = text;
  }

  // Number the picked ones in order, as the form reads them, and hide the
  // list when it's empty.
  function renumberPicked(picker) {
    var name = picker.getAttribute("data-related");
    var single = picker.hasAttribute("data-single");
    var list = picker.querySelector("[data-related-picked]");
    list.querySelectorAll("[data-related-item]").forEach(function (item, i) {
      var prefix = single ? name : name + "[" + (i + 1) + "]";
      item.querySelector("[data-related-id]").name = prefix + "[id]";
      item.querySelector("[data-related-name]").name = prefix + "[name]";
    });
    list.hidden = !list.querySelector("[data-related-item]");
  }

  function pick(form, button) {
    var picker = button.closest("[data-related]");
    var list = picker.querySelector("[data-related-picked]");
    var id = button.getAttribute("data-id");
    var name = button.getAttribute("data-name");
    var already = Array.prototype.some.call(list.querySelectorAll("[data-related-id]"), function (input) {
      return input.value === id;
    });
    if (!already) {
      if (picker.hasAttribute("data-single")) list.textContent = "";
      var item = document.getElementById("project-related-item").content.firstElementChild.cloneNode(true);
      item.querySelector(".related-name").textContent = name;
      item.querySelector("[data-related-id]").value = id;
      item.querySelector("[data-related-name]").value = name;
      item.querySelector("[data-remove-related]").setAttribute("aria-label", "Remove " + name);
      list.appendChild(item);
      renumberPicked(picker);
      window.DetailForm.changed(form);
    }
    said(picker, "Added " + name);
    var query = picker.querySelector("[data-related-query]");
    picker.querySelector("[data-related-results]").textContent = "";
    query.value = "";
    query.focus();
  }

  function unpick(form, button) {
    var picker = button.closest("[data-related]");
    var item = button.closest("[data-related-item]");
    var name = item.querySelector("[data-related-name]").value;
    item.remove();
    renumberPicked(picker);
    window.DetailForm.changed(form);
    said(picker, "Removed " + name);
    picker.querySelector("[data-related-query]").focus();
  }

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
    } else if ((target = e.target.closest("[data-pick-related]"))) {
      pick(form, target);
    } else if ((target = e.target.closest("[data-remove-related]"))) {
      unpick(form, target);
    }
  });

  document.addEventListener("change", function (e) {
    if (e.target.matches && e.target.matches(FORM + " [data-resource-upload]")) upload(e.target);
  });
})();
