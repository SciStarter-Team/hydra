// The "View map…" toggles of the pages that show an area in place
// (`CoverageMap`, src/component/coverage_map.rs), as orrery's coverage maps
// (templates/components/coverage_map/script.stpl.html) behave: a click shows
// the area's map under its toggle, which then reads "Hide map", and the next
// hides it again. MapLibre is fetched the first time a map is shown
// (`scistarter_maps`, area-map.js), and not before. One listener, on the
// document, serves every toggle on the page.
(function () {
  if (window.scistarter_coverage_maps) return;
  window.scistarter_coverage_maps = true;

  function close(toggle, container) {
    container.hidden = true;
    toggle.setAttribute('aria-expanded', 'false');
    toggle.textContent = 'View map…';
  }

  document.addEventListener('click', async function (event) {
    var toggle = event.target.closest('[data-coverage-map]');
    if (!toggle) return;
    var container = document.getElementById(toggle.getAttribute('aria-controls'));
    var payload = document.getElementById(toggle.dataset.coverageMap);
    if (!container || !payload) return;
    event.preventDefault();

    if (!container.hidden) {
      close(toggle, container);
      return;
    }

    container.hidden = false;
    toggle.setAttribute('aria-expanded', 'true');
    toggle.textContent = 'Hide map';

    try {
      await scistarter_maps.load();
    } catch (err) {
      // The reader keeps the place's words rather than an empty box, and the
      // next click tries again.
      close(toggle, container);
      console.error('coverage map assets failed to load', err);
      return;
    }
    // Hidden again while MapLibre loaded: the map is drawn when it's next
    // shown, so that it's fitted to the box it's shown in.
    if (container.hidden) return;

    if (!container.coverage_map) {
      var geometry = JSON.parse(payload.textContent);
      container.coverage_map = scistarter_maps.area_map(container.querySelector('.display'), geometry);
    } else {
      // A map measures a hidden container as zero-sized.
      container.coverage_map.resize();
    }
  });
})();
