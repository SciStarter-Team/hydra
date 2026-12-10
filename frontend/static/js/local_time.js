(function () {
  var MONTHS_SHORT = ['JAN', 'FEB', 'MAR', 'APR', 'MAY', 'JUN', 'JUL', 'AUG', 'SEP', 'OCT', 'NOV', 'DEC'];

  // How the formats that read as a moment are written; any of them can also
  // be written as a span.
  var OPTIONS = {
    'date': { year: 'numeric', month: 'long', day: 'numeric' },
    'long-date': { weekday: 'long', year: 'numeric', month: 'long', day: 'numeric' },
    'short-date': { year: 'numeric', month: 'short', day: 'numeric' },
    'time': { hour: 'numeric', minute: '2-digit' },
    'datetime': { year: 'numeric', month: 'long', day: 'numeric', hour: 'numeric', minute: '2-digit' }
  };

  // The short name of the zone `tz` (the viewer's own when none is given)
  // at `at`, or now, as the event forms name zones whatever the viewer's
  // language: "PDT", "GMT+3". New York is EDT in July and EST in January.
  function zoneName(tz, at) {
    try {
      var options = { timeZoneName: 'short' };
      if (tz) options.timeZone = tz;
      var parts = new Intl.DateTimeFormat('en-US', options)
        .formatToParts(at ? new Date(at) : new Date());
      var name = parts.find(function (p) { return p.type === 'timeZoneName'; });
      return name ? name.value : (tz || '');
    } catch (e) {
      return tz || '';
    }
  }
  window.LocalTime = { zoneName: zoneName };

  // The clocks a node is told on: a place's, named by `data-zone`, or the
  // viewer's own (none). A `datetime` that's a date alone ("2026-12-20"),
  // an all-day session's (`local_days`), names a day rather than a moment,
  // the same day wherever it's read: it's parsed as midnight UTC, and told
  // on UTC's clocks.
  function zoneOf(node) {
    if (node.getAttribute('datetime').indexOf('T') < 0) return 'UTC';
    return node.getAttribute('data-zone');
  }

  // How to write `options` on a node's clocks, in `locale` (the reader's
  // when none is given). A zone the browser doesn't know is written on the
  // reader's own clocks instead, as orrery's event page writes it.
  function formatter(node, options, locale) {
    var zone = zoneOf(node);
    if (zone) {
      try {
        return new Intl.DateTimeFormat(locale, Object.assign({}, options, { timeZone: zone }));
      } catch (e) {
        // An unknown zone: the reader's own.
      }
    }
    return new Intl.DateTimeFormat(locale, options);
  }

  // The options `format` writes a node with: with the name of its clocks'
  // zone, short and in the reader's own words, when `data-named-zone` asks
  // for it and the format tells the time of day ("9:30 AM EST").
  function optionsFor(node, format) {
    var base = OPTIONS[format];
    if (!node.hasAttribute('data-named-zone') || !('hour' in base)) return base;
    return Object.assign({}, base, { timeZoneName: 'short' });
  }

  // The year, month (1-12) and day of `d` on the node's clocks.
  function calendar(node, d) {
    var parts = {};
    formatter(node, { year: 'numeric', month: 'numeric', day: 'numeric' }, 'en-US')
      .formatToParts(d)
      .forEach(function (p) { parts[p.type] = Number(p.value); });
    return parts;
  }

  function formatNode(node) {
    if (node.dataset.localTimeApplied === '1') return;
    var iso = node.getAttribute('datetime');
    if (!iso) return;
    var d = new Date(iso);
    if (isNaN(d.getTime())) return;
    var format = node.getAttribute('data-format');
    var text;

    try {
      if (OPTIONS[format]) {
        var written = formatter(node, optionsFor(node, format));
        if (node.hasAttribute('data-end')) {
          // A span (`local_time_range`): formatRange writes what both ends
          // share only once, so a session reads "March 5, 2027, 9:30 –
          // 11:00 PM EST", and names the zone at each end of a span across
          // a change of the clocks.
          var end = new Date(node.getAttribute('data-end'));
          if (isNaN(end.getTime())) return;
          text = written.formatRange
            ? written.formatRange(d, end)
            : written.format(d) + ' \u2013 ' + written.format(end);
        } else {
          text = written.format(d);
        }
      } else {
        var day = calendar(node, d);
        switch (format) {
          case 'month':
            text = MONTHS_SHORT[day.month - 1];
            break;
          case 'day':
            text = String(day.day);
            break;
          case 'year':
            text = String(day.year);
            break;
          case 'month-day':
            text = MONTHS_SHORT[day.month - 1] + ' ' + day.day;
            break;
          default:
            return;
        }
      }
    } catch (e) {
      // Whatever this browser can't write, the server's text stands for.
      return;
    }
    node.textContent = text;
    node.dataset.localTimeApplied = '1';
  }

  function convertTimes(root) {
    var scope = root && root.querySelectorAll ? root : document;
    var nodes = scope.querySelectorAll('time[datetime][data-format]');
    for (var i = 0; i < nodes.length; i++) formatNode(nodes[i]);
    if (root && root.nodeType === 1 && root.matches && root.matches('time[datetime][data-format]')) {
      formatNode(root);
    }
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', function () { convertTimes(); });
  } else {
    convertTimes();
  }
  document.addEventListener('htmx:after:settle', function (e) { convertTimes(e.target); });
  // An outerHTML swap's settle event goes to the element it replaced, no
  // longer in the page; each new root is processed once it's in.
  document.addEventListener('htmx:after:process', function (e) { convertTimes(e.target); });
})();
