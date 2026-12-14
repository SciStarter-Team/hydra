// What an event's or a project's page does in the browser
// (templates/pages/{event,project}_page_content.stpl.html): keeps its
// calendar menu to one open at a time, shows the bar along the window's
// foot (always, on a phone; on a tablet, while the panel's button is out of
// sight), and says once the hours an event's dates all share. Its dialogs
// are detail-dialogs.js's, and the map of its area coverage-map.js's.
(function () {
  // The bar along the window's foot (`data-action-bar`) offers the panel's
  // button where the page is one column, as on a phone or a tablet. On a
  // phone it's always shown, from the moment the page opens, whichever way
  // the phone is held: a phone on its side is as wide as a tablet, but no
  // taller than a phone is wide (`phone`, as orrery tests it). On a tablet,
  // it's shown while the panel's own button is out of sight, and goes while
  // it's in sight, so the two are never seen together there: it's shown
  // (`data-shown`) by sliding into view (pages/detail.css). In two columns
  // (`columns`, as pages/detail.css has them), on a desktop, there's no bar.
  // It comes `hidden`, which holds there, for a bar with nothing to offer,
  // and for a visitor without scripts, who has the panel's button. A swap
  // that puts in new ones (a project's, once it's joined) has those watched
  // instead, and a bar put in place of one on show is shown at once, rather
  // than sliding in again.
  var phone = window.matchMedia('(max-width: 767px), (max-height: 540px)');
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
        (!phone.matches && !window.IntersectionObserver)) {
      bar.hidden = true;
      shown = false;
      bar.removeAttribute('data-shown');
      return;
    }
    if (phone.matches) shown = true;
    bar.toggleAttribute('data-shown', shown);
    bar.hidden = false;
    if (phone.matches) return;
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

  // Hours every date of an event shares are said once
  // (`data-shared-hours`), rather than under each date (`data-session-hours`):
  // when, on the clocks they're shown on, each date's hours are the same.
  // They're compared as times of day alone, so dates on either side of a
  // change of clocks still share them, and are then said with the zone's
  // name for either side ("PT"); dates all on one side keep the name they
  // were written with ("PST"). An all-day date's hours are the words "All
  // day"; a date over days has none, so then nothing is shared. Run after
  // local_time.js, deferred in the head, has written the times in the
  // reader's locale. As orrery's event page says them.
  function shareHours() {
    var shared = document.querySelector('#detail-page [data-shared-hours]');
    if (!shared) return;
    var lines = Array.prototype.slice.call(document.querySelectorAll('#detail-page [data-session-hours]'));
    var sessions = document.querySelectorAll('#detail-page .event__session');
    // A time's hours on its clocks (`data-zone`, else the reader's), written
    // with `options`; null where this browser can't.
    function hours(time, options) {
      var zone = time.getAttribute('data-zone');
      var written;
      try {
        written = new Intl.DateTimeFormat(undefined, Object.assign(
          { hour: 'numeric', minute: '2-digit' }, options, zone ? { timeZone: zone } : {}));
      } catch (e) {
        return null;
      }
      var begin = new Date(time.getAttribute('datetime'));
      if (!time.hasAttribute('data-end')) return written.format(begin);
      var end = new Date(time.getAttribute('data-end'));
      return written.formatRange
        ? written.formatRange(begin, end)
        : written.format(begin) + ' \u2013 ' + written.format(end);
    }
    // Each date's hours as a time of day alone, or its words.
    var bare = lines.map(function (line) {
      var time = line.querySelector('time');
      return time ? hours(time, {}) : line.textContent.trim();
    });
    var said = lines.map(function (line) { return line.textContent.trim(); });
    if (lines.length < 2 || lines.length !== sessions.length ||
        !bare.every(function (text) { return text !== null && text === bare[0]; })) return;
    var text = said[0];
    if (!said.every(function (one) { return one === said[0]; })) {
      var time = lines[0].querySelector('time');
      text = (time && hours(time, { timeZoneName: 'shortGeneric' })) || bare[0];
    }
    shared.querySelector('[data-shared-hours-text]').textContent = text;
    lines.forEach(function (line) { line.hidden = true; });
    shared.hidden = false;
  }

  function ready() {
    watchBar();
    shareHours();
    phone.addEventListener('change', watchBar);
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
