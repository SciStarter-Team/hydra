// The fields of the project and event forms that link to other projects or
// events (`RelatedPicker`, src/add/related.rs): each a combobox
// (js/combobox.js) whose options its search sends (`RelatedResults`), whose
// choice joins those picked or, in a field holding one at most
// (`data-single`), takes the place of what it held. A pick is a copy of the
// picker's own blank one (`data-related-template`), its fields named in the
// order of those picked, which is the order they're saved in. Once a field
// that holds several has one, its search is put away behind "+ Add another"
// (`data-collapsed`, `data-related-more`), which brings it back. What the
// form makes of the change is detail-form.js's (`DetailForm.changed`).
(function () {
  "use strict";

  function said(picker, text) {
    var status = picker.querySelector("[data-related-status]");
    if (status) status.textContent = text;
  }

  function changed(picker) {
    var form = picker.closest("form");
    if (form && window.DetailForm) window.DetailForm.changed(form);
  }

  // Name the picked ones' fields for their places, from 1, as the form reads
  // them, and hide the list when it's empty.
  function renumber(picker) {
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

  function pick(option) {
    var picker = option.closest("[data-related]");
    var list = picker.querySelector("[data-related-picked]");
    var id = option.getAttribute("data-id");
    var name = option.getAttribute("data-name");
    var already = Array.prototype.some.call(list.querySelectorAll("[data-related-id]"), function (input) {
      return input.value === id;
    });
    if (!already) {
      if (picker.hasAttribute("data-single")) list.textContent = "";
      var template = picker.querySelector("template[data-related-template]");
      var item = template.content.firstElementChild.cloneNode(true);
      item.querySelector(".related-name").textContent = name;
      item.querySelector("[data-related-id]").value = id;
      item.querySelector("[data-related-name]").value = name;
      var remove = item.querySelector("[data-remove-related]");
      remove.setAttribute("aria-label", remove.textContent + ": " + name);
      list.appendChild(item);
      renumber(picker);
      changed(picker);
    }
    said(picker, "Added " + name);
    var query = picker.querySelector("[data-related-query]");
    query.value = "";
    if (picker.hasAttribute("data-single")) {
      query.focus();
    } else {
      picker.setAttribute("data-collapsed", "");
      picker.querySelector("[data-related-more]").focus();
    }
  }

  function unpick(button) {
    var picker = button.closest("[data-related]");
    var item = button.closest("[data-related-item]");
    var name = item.querySelector("[data-related-name]").value;
    item.remove();
    renumber(picker);
    changed(picker);
    said(picker, "Removed " + name);
    // With none left, the search comes back.
    if (picker.querySelector("[data-related-picked]").hidden) picker.removeAttribute("data-collapsed");
    var more = picker.querySelector("[data-related-more]");
    if (more && picker.hasAttribute("data-collapsed")) more.focus();
    else picker.querySelector("[data-related-query]").focus();
  }

  function more(button) {
    var picker = button.closest("[data-related]");
    picker.removeAttribute("data-collapsed");
    picker.querySelector("[data-related-query]").focus();
  }

  document.addEventListener("click", function (e) {
    if (!e.target.closest) return;
    var button = e.target.closest("[data-related] [data-remove-related]");
    if (button) unpick(button);
    var again = e.target.closest("[data-related] [data-related-more]");
    if (again) more(again);
  });

  document.addEventListener("ss:pick", function (e) {
    if (e.target.closest && e.target.closest("[data-related]")) pick(e.target);
  });
})();
