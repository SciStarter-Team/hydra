// What the design pages (design-guide.html, icons.html) share: colors read
// as hex, values shown as buttons that copy themselves, and the contents
// list. Loaded before each page's own script, which reads it as
// `window.designGuide`.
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
        spot.replaceWith(iconElement(named[key], spot.dataset.iconClass, spot.dataset.iconId));
      });
    }, function () {
      spots.forEach(function (spot) {spot.textContent = '?';});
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

  return {
    toHex: toHex, px: px, copyable: copyable, copyButton: copyButton, put: put, joined: joined,
    contents: contents, icons: icons, iconElement: iconElement, drawIcons: drawIcons
  };
})();
