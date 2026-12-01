// What an event's or a project's page does in the browser
// (templates/pages/{event,project}_page_content.stpl.html): draws the area
// it covers on a map, keeps its calendar menu to one open at a time, and
// shows a long description's beginning until it's asked for whole. Its
// dialogs are detail-dialogs.js's.
(function () {
  // An area's map: the GeoJSON geometry in the element's `data-region`,
  // drawn and fitted (area-map.js), once MapLibre has loaded.
  function drawRegion(element) {
    if (typeof maplibregl === 'undefined' || element.dataset.drawn === '1') return;
    var geometry;
    try {
      geometry = JSON.parse(element.dataset.region);
    } catch (e) {
      return;
    }
    if (!geometry || !geometry.coordinates) return;
    element.dataset.drawn = '1';
    window.scistarter_maps.area_map(element, geometry);
  }

  function drawRegions() {
    document.querySelectorAll('#detail-page [data-region]').forEach(drawRegion);
  }

  // A long description shows its beginning until it's asked for whole: its
  // "See more" appears only when there is more than shows.
  function collapse() {
    document.querySelectorAll('#detail-page .project__more').forEach(function (more) {
      var prose = document.getElementById(more.getAttribute('aria-controls'));
      if (!prose || prose.scrollHeight <= prose.clientHeight) return;
      more.hidden = false;
      more.addEventListener('click', function () {
        var open = prose.classList.toggle('project__collapsible--open');
        more.setAttribute('aria-expanded', open ? 'true' : 'false');
        more.textContent = open ? 'See less' : 'See more';
      });
    });
  }

  function ready() {
    drawRegions();
    collapse();
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', ready);
  } else {
    ready();
  }

  // One calendar menu open at a time, and a click elsewhere closes it.
  document.addEventListener('click', function (event) {
    document.querySelectorAll('#detail-page .event__calendar[open]').forEach(function (menu) {
      if (!menu.contains(event.target)) menu.removeAttribute('open');
    });
  });
})();
