// The project form's own (src/project/form.rs), adding a project or editing
// one: its lists of rows (publications, investigators, resources), a
// resource's upload, and the related projects picked. What it shares with the
// event form, the problems it tells as the person goes and what leaving it
// unsaved asks, is detail-form.js's; which parts show for which answers is
// its stylesheet's (`data-when`).
(function () {
  "use strict";

  var FORM = "form[data-project-form]";

  // A new key for a row or a related project: one past any the form has
  // given, so that a row's fields keep their names as others come and go.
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
  // Related projects: each found by a search whose options the server
  // sends (`RelatedResults`, src/project/form.rs), a combobox
  // (js/combobox.js), as orrery's project form has it.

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

  // A project found joins those picked; a picker that holds only one
  // replaces it.
  function pick(form, option) {
    var picker = option.closest("[data-related]");
    var list = picker.querySelector("[data-related-picked]");
    var id = option.getAttribute("data-id");
    var name = option.getAttribute("data-name");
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
    } else if ((target = e.target.closest("[data-remove-related]"))) {
      unpick(form, target);
    }
  });

  document.addEventListener("change", function (e) {
    if (e.target.matches && e.target.matches(FORM + " [data-resource-upload]")) upload(e.target);
  });

  document.addEventListener("ss:pick", function (e) {
    var form = e.target.closest && e.target.closest(FORM);
    if (form && e.target.closest("[data-related]")) pick(form, e.target);
  });
})();
