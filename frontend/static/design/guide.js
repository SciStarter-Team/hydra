// What the design pages share: colors read as hex and named, values shown as
// buttons that copy themselves, the contents list, the site's icons, and
// what WordPress's editors pick from. Loaded first, before guide-measure.js
// and guide-build.js, which add to it, and before each page's own script,
// which reads it as `window.designGuide` and calls its `start()`.
window.designGuide = (function () {
  'use strict';

  // Normalize any CSS color to #RRGGBB through the canvas, which accepts every
  // syntax the browser does. Transparent colors normalize to null.
  var ctx = document.createElement('canvas').getContext('2d');
  function toHex(css) {
    ctx.fillStyle = '#000';
    ctx.fillStyle = css;
    var v = ctx.fillStyle;
    return v.charAt(0) === '#' ? v.toUpperCase() : null;
  }

  function px(n) {return (Math.round(n * 10) / 10) + 'px';}

  // Every value is described as a list of parts: plain strings, and values a
  // reader may want to paste into an editor, which `put` renders as buttons
  // that copy themselves.
  function copyable(value) {return {copy: String(value)};}
  function copyButton(value, label) {
    var btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'dg-copy';
    btn.dataset.copy = value;
    btn.textContent = label || value;
    btn.setAttribute('aria-label', label ? label : 'Copy ' + value);
    return btn;
  }
  function put(el, parts) {
    el.replaceChildren();
    [].concat(parts).forEach(function (part) {
      el.appendChild(typeof part === 'string' ? document.createTextNode(part) : copyButton(part.copy));
    });
  }
  // Joins descriptions with a separator string.
  function joined(list, separator) {
    return list.reduce(function (out, parts, i) {
      return out.concat(i ? [separator] : [], parts);
    }, []);
  }

  // The contents: under each section, its subsections (its own headings
  // with an id), and beside every one of those headings a link to it.
  function anchorTo(heading, id) {
    var link = document.createElement('a');
    link.className = 'dg-anchor';
    link.href = '#' + id;
    link.textContent = '#';
    link.setAttribute('aria-label', 'Link to ' + heading.textContent.trim());
    heading.appendChild(document.createTextNode(' '));
    heading.appendChild(link);
  }
  function contents() {
    document.querySelectorAll('.dg-toc > ol > li > a[href^="#"]').forEach(function (entry) {
      var section = document.getElementById(entry.getAttribute('href').slice(1));
      if (!section) return;
      var title = section.querySelector(':scope > h2');
      if (title) anchorTo(title, section.id);
      var subsections = section.querySelectorAll(':scope > h3[id]');
      if (!subsections.length) return;
      var list = document.createElement('ol');
      subsections.forEach(function (heading) {
        var item = document.createElement('li'), link = document.createElement('a');
        link.href = '#' + heading.id;
        link.textContent = heading.textContent.trim();
        item.appendChild(link);
        list.appendChild(item);
        anchorTo(heading, heading.id);
      });
      entry.parentNode.appendChild(list);
    });
  }

  // Every icon the site draws, as the site draws it (/-design/icons.json,
  // src/design.rs), fetched once.
  var iconSet = null;
  function icons() {
    if (!iconSet) {
      iconSet = fetch('/-design/icons.json').then(function (response) {
        if (!response.ok) throw new Error('The icons answered ' + response.status);
        return response.json();
      });
    }
    return iconSet;
  }
  // An icon's markup made an element, with `classes` added to its own.
  function iconElement(icon, classes, id) {
    var holder = document.createElement('div');
    holder.innerHTML = icon.svg;
    var svg = holder.firstElementChild;
    (classes || '').split(' ').forEach(function (c) {if (c) svg.classList.add(c);});
    if (id) svg.id = id;
    return svg;
  }
  // Draws each placeholder for an icon, `data-line-icon="Pin"` or
  // `data-social-mark="X"`, as the site draws it, with the classes it names
  // in `data-icon-class` and the id in `data-icon-id`. A placeholder for an
  // icon the site doesn't have becomes a question mark. Settles once every
  // placeholder is drawn, or, if the icons couldn't be had, with each one
  // left a question mark.
  function drawIcons() {
    var spots = document.querySelectorAll('[data-line-icon], [data-social-mark]');
    return icons().then(function (set) {
      var named = {};
      set.line.forEach(function (icon) {named['line:' + icon.name] = icon;});
      set.social.forEach(function (icon) {named['social:' + icon.name] = icon;});
      spots.forEach(function (spot) {
        var key = spot.dataset.lineIcon ? 'line:' + spot.dataset.lineIcon : 'social:' + spot.dataset.socialMark;
        if (!named[key]) {spot.textContent = '?'; return;}
        var drawn = iconElement(named[key], spot.dataset.iconClass, spot.dataset.iconId);
        drawn.dataset.icon = named[key].name;
        spot.replaceWith(drawn);
      });
    }, function () {
      spots.forEach(function (spot) {spot.textContent = '?';});
    });
  }

  // The site's colors, by the names the guide gives them: the one list of
  // those names. Each value is read from the site's own color variable
  // (--color-primary for "primary"), so that a color changed in the
  // stylesheet is changed here too. The slugs are the stylesheet's, which
  // are also, where WordPress's palette has the color, the palette's.
  var COLORS = [
    ['primary', 'Aqua'], ['primary-dark', 'Indigo'], ['primary-action', 'Link Teal'],
    ['primary-action-dark', 'Deep Teal'], ['primary-light', 'Sky Blue'], ['linework', 'Line Blue'],
    ['accent1', 'Coral'], ['accent1-action', 'Coral Action'], ['accent1-dark', 'Brick'],
    ['white', 'White'], ['neutral-xlight', 'Off-White'], ['neutral-light', 'Light Gray'],
    ['neutral-mid', 'Mid Gray'], ['hint', 'Hint Gray'], ['neutral-dark', 'Charcoal'], ['black', 'Black'],
    ['accent2', 'Chartreuse', 'retired'], ['accent2-dark', 'Moss', 'retired'],
    ['orange', 'Old Orange', 'retired'], ['action-blue', 'Old Link Blue', 'retired']
  ];
  var colorSet = null;
  // {value: slug → hex, name: slug → name, byHex: hex → name, retired: slug → bool}.
  // A probe takes each variable as its background, so the browser resolves
  // whatever the variable holds into one color.
  function colors() {
    if (colorSet) return colorSet;
    var probe = document.createElement('span');
    probe.setAttribute('aria-hidden', 'true');
    probe.style.cssText = 'position:absolute;visibility:hidden;width:0;height:0;';
    document.body.appendChild(probe);
    colorSet = {value: {}, name: {}, byHex: {}, retired: {}};
    COLORS.forEach(function (entry) {
      var slug = entry[0];
      probe.style.backgroundColor = '';
      probe.style.backgroundColor = 'var(--color-' + slug + ')';
      var hex = toHex(getComputedStyle(probe).backgroundColor);
      colorSet.value[slug] = hex;
      colorSet.name[slug] = entry[1];
      colorSet.retired[slug] = entry[2] === 'retired';
      // A retired color that matches a current one keeps the current name.
      if (hex && !colorSet.byHex[hex]) colorSet.byHex[hex] = entry[1] + (entry[2] ? ' (retired)' : '');
    });
    probe.remove();
    return colorSet;
  }

  // The site's layout containers, measured for their widths: the page
  // container and the reading column, made once for any page that asks.
  function probes() {
    var holder = document.getElementById('dg-probes');
    if (holder) return holder;
    holder = document.createElement('div');
    holder.id = 'dg-probes';
    holder.setAttribute('aria-hidden', 'true');
    holder.style.cssText = 'position:absolute; visibility:hidden; height:0; overflow:hidden;';
    holder.innerHTML = '<div class="ss-container" id="probe-page"></div>' +
      '<div class="ss-small-container" id="probe-reading"></div>';
    document.body.appendChild(holder);
    return holder;
  }

  // A stand-in for a sample shown on another page: elements made from a
  // description such as "div#finder-page article.finder-card h3.finder-card__title",
  // each inside the one before, in the hidden probes, so that the site's
  // styles reach the last as they reach the real one. Made once per
  // description.
  var standIns = {};
  function standIn(description) {
    if (standIns[description]) return standIns[description];
    var parent = probes(), el = null;
    description.trim().split(/\s+/).forEach(function (token) {
      var m = /^([a-z0-9]+)((?:[.#][\w-]+)*)$/i.exec(token);
      if (!m) return;
      el = document.createElement(m[1]);
      (m[2].match(/[.#][\w-]+/g) || []).forEach(function (part) {
        if (part.charAt(0) === '#') el.id = part.slice(1);
        else el.classList.add(part.slice(1));
      });
      parent.appendChild(el);
      parent = el;
    });
    if (el) el.textContent = 'Sample';
    standIns[description] = el;
    return el;
  }

  // What WordPress's editors pick from (/-design/wordpress.json,
  // src/design.rs): its palette, its font sizes, and its theme's own styles.
  // Settles with null if WordPress couldn't be read, so that the guide still
  // shows everything else.
  var wordpressSettings = null;
  function wordpress() {
    if (!wordpressSettings) {
      wordpressSettings = fetch('/-design/wordpress.json').then(function (response) {
        if (!response.ok) throw new Error('WordPress\'s settings answered ' + response.status);
        return response.json();
      }).then(null, function () {return null;});
    }
    return wordpressSettings;
  }

  // Everything the page shows that's worked out: icons drawn first, since
  // samples measure with them; then the measurements (guide-measure.js);
  // then the build panels and the WordPress steps (guide-build.js), which
  // read what was measured and what WordPress offers. Then `after`, the
  // page's own.
  function start(after) {
    probes();
    return Promise.all([drawIcons(), wordpress()]).then(function (got) {
      var wp = got[1];
      contents();
      if (api.measure) api.measure();
      if (api.build) api.build(wp);
      if (after) after(wp);
    });
  }

  // Clicking any copy button copies its value. The button keeps its width
  // while it says "Copied", so the text around it doesn't shift.
  document.addEventListener('click', function (event) {
    var btn = event.target.closest('.dg-copy');
    if (!btn) return;
    var value = btn.dataset.copy, shown = btn.textContent;
    navigator.clipboard.writeText(value).then(function () {
      var status = document.getElementById('dg-status');
      if (status) status.textContent = 'Copied';
      btn.style.minWidth = btn.offsetWidth + 'px';
      btn.textContent = 'Copied';
      setTimeout(function () {
        btn.textContent = shown;
        btn.style.minWidth = '';
      }, 1200);
    });
  });

  var api = {
    toHex: toHex, px: px, copyable: copyable, copyButton: copyButton, put: put, joined: joined,
    contents: contents, icons: icons, iconElement: iconElement, drawIcons: drawIcons,
    colors: colors, probes: probes, standIn: standIn, wordpress: wordpress, start: start
  };
  return api;
})();
