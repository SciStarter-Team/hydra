// What an event's or a project's page does in the browser
// (templates/pages/{event,project}_page_content.stpl.html): draws the area
// it covers on a map, keeps its calendar menu to one open at a time,
// shows a long description's beginning until it's asked for whole, and
// shows the bar along the window's foot (always, on a phone; wider, while
// the panel's button is out of sight). Its dialogs are detail-dialogs.js's.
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

  // The bar along the window's foot (`data-action-bar`) offers the panel's
  // button where the page is one column, as on a phone or a tablet. On a
  // phone it's always shown, from the moment the page opens. Wider, it's
  // shown while the panel's own button is out of sight, and goes while it's
  // in sight, so the two are never seen together there: it's shown
  // (`data-shown`) by sliding into view (pages/detail.css). In two columns
  // (`columns`, as pages/detail.css has them), on a desktop, there's no bar.
  // It comes `hidden`, which holds there, for a bar with nothing to offer,
  // and for a visitor without scripts, who has the panel's button. A swap
  // that puts in new ones (a project's, once it's joined) has those watched
  // instead, and a bar put in place of one on show is shown at once, rather
  // than sliding in again.
  var wide = window.matchMedia('(min-width: 768px)');
  var columns = window.matchMedia('(min-width: 960px)');
  var watching = null;
  var shown = false;
  function watchBar() {
    if (watching) {
      watching.disconnect();
      watching = null;
    }
    var bar = document.querySelector('#detail-page [data-action-bar]');
    if (!bar) return;
    var button = document.querySelector('#detail-page .detail__panel .detail__primary');
    if (columns.matches || !button || !bar.querySelector('a, button') ||
        (wide.matches && !window.IntersectionObserver)) {
      bar.hidden = true;
      shown = false;
      bar.removeAttribute('data-shown');
      return;
    }
    if (!wide.matches) shown = true;
    bar.toggleAttribute('data-shown', shown);
    bar.hidden = false;
    if (!wide.matches) return;
    watching = new IntersectionObserver(function (entries) {
      shown = !entries[entries.length - 1].isIntersecting;
      bar.toggleAttribute('data-shown', shown);
    });
    watching.observe(button);
  }

  // htmx processes each element a swap put in the page. (Its settle event
  // fires on what was swapped out, which an outerHTML swap has taken out of
  // the page, so it doesn't reach the document.)
  document.addEventListener('htmx:after:process', function (event) {
    if (event.target instanceof Element && event.target.closest('#detail-page')) watchBar();
  });

  function ready() {
    drawRegions();
    collapse();
    watchBar();
    wide.addEventListener('change', watchBar);
    columns.addEventListener('change', watchBar);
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
