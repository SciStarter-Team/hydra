// What the detail pages and the finders share in the browser
// (#detail-page, #finder-page): their dialogs.
//
// - A dialog opens from the control naming it in `data-open-dialog`, and
//   closes from a `data-close-dialog` control inside it, or a click on its
//   backdrop.
// - An opener of the page's map dialog (`CoverageMapOpener`,
//   src/component/coverage_map.rs) titles the dialog for its area and draws
//   the area on the one map the dialog keeps (`scistarter_maps`,
//   area-map.js).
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

  document.addEventListener('click', function (event) {
    var opener = event.target.closest(':is(' + PAGES + ') [data-open-dialog]');
    if (opener) {
      var dialog = document.getElementById(opener.dataset.openDialog);
      if (dialog && dialog.showModal) {
        event.preventDefault();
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
})();
