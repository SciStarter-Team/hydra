// What the detail pages and the finders share in the browser
// (#detail-page, #finder-page): their dialogs.
//
// - A dialog opens from the control naming it in `data-open-dialog`, and
//   closes from a `data-close-dialog` control inside it, or a click on its
//   backdrop.
// - A dialog marked `data-open-on-load` opens with the page, once: it thanks
//   a visitor for what they just submitted (`new=true`), which reloading the
//   page doesn't do again, since the address loses the `new`.
// - An opener of the page's map dialog (`CoverageMapOpener`,
//   src/component/coverage_map.rs) titles the dialog for its area and draws
//   the area on the one map the dialog keeps (`scistarter_maps`,
//   area-map.js).
// - An opener of the sign-in dialog (`SignInDialog`,
//   src/component/detail_page/sign_in.rs) names what the visitor set out to
//   do (`data-sign-in`): the dialog shows its part of what it says
//   (`data-sign-in-for`), and keeps it (`data-wanted`), which detail-page.js
//   remembers for when the visitor is back.
//
// Everything is listened for on the document, since the controls are
// swapped in and out as the visitor acts on the page.
(function () {
  if (window.scistarter_dialogs) return;
  window.scistarter_dialogs = true;

  var PAGES = '#detail-page, #finder-page';

  // The page's map dialog, titled for the area its opener names and showing
  // it. The wait for MapLibre, even once it's loaded, lets the dialog open
  // first, so the map measures it open.
  async function open_coverage(opener, dialog) {
    var payload = document.getElementById(opener.dataset.coverageDialog);
    if (!payload) return;
    var geometry = JSON.parse(payload.textContent);

    var title = dialog.querySelector('[data-coverage-title]');
    if (title) title.textContent = opener.dataset.coverageName;

    try {
      await scistarter_maps.load();
    } catch (err) {
      // The page the link names shows the map itself.
      console.error(err);
      dialog.close();
      window.location.href = opener.href;
      return;
    }
    if (!dialog.open) return;

    if (!dialog.coverage_map) {
      dialog.coverage_map = scistarter_maps.area_map(dialog.querySelector('.coverage-dialog__map'), geometry);
      return;
    }
    var map = dialog.coverage_map;
    map.resize();
    if (map.loaded()) {
      scistarter_maps.show_area(map, geometry);
    } else {
      map.once('load', function () { scistarter_maps.show_area(map, geometry); });
    }
  }

  // The sign-in dialog's part for what `opener` was for.
  function show_sign_in(opener, dialog) {
    var wanted = opener.dataset.signIn;
    dialog.dataset.wanted = wanted;
    dialog.querySelectorAll('[data-sign-in-for]').forEach(function (part) {
      part.hidden = part.dataset.signInFor !== wanted;
    });
  }

  document.addEventListener('click', function (event) {
    var opener = event.target.closest(':is(' + PAGES + ') [data-open-dialog]');
    if (opener) {
      var dialog = document.getElementById(opener.dataset.openDialog);
      if (dialog && dialog.showModal) {
        event.preventDefault();
        if (opener.dataset.signIn) show_sign_in(opener, dialog);
        dialog.showModal();
        if (opener.dataset.coverageDialog) open_coverage(opener, dialog);
      }
      return;
    }
    var closer = event.target.closest(':is(' + PAGES + ') [data-close-dialog]');
    if (closer) {
      var owner = closer.closest('dialog');
      if (owner) owner.close();
      return;
    }
    if (event.target.matches(':is(' + PAGES + ') dialog[open]')) event.target.close();
  });

  function open_on_load() {
    document.querySelectorAll(':is(' + PAGES + ') dialog[data-open-on-load]').forEach(function (dialog) {
      if (!dialog.showModal || dialog.open) return;
      dialog.showModal();
      var address = new URL(window.location.href);
      address.searchParams.delete('new');
      window.history.replaceState(null, '', address);
    });
  }
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', open_on_load);
  } else {
    open_on_load();
  }
})();
