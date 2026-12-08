// The design pages' measurements: every value a page states is read here,
// from the site's stylesheet and from the live samples on the page, so that
// no page keeps a copy of a value that could drift from the CSS. A page
// marks where a value goes with a data attribute (data-hex, data-measure,
// data-space, data-var-px, ...) and this fills it in; a page that has none
// of a kind is simply passed over. Run by `designGuide.start()` (guide.js),
// once the icons the samples show are drawn.
(function () {
  'use strict';
  window.designGuide.measure = function () {
    var guide = window.designGuide;
    var toHex = guide.toHex, px = guide.px, copyable = guide.copyable, put = guide.put, joined = guide.joined;
    var root = document.documentElement;
    var rootStyle = getComputedStyle(root);
    var rootPx = parseFloat(rootStyle.fontSize);

    function lengthPx(value) {
      value = value.trim();
      if (value.slice(-3) === 'rem') return parseFloat(value) * rootPx;
      if (value.slice(-2) === 'px') return parseFloat(value);
      return NaN;
    }

    function varPx(name) {return lengthPx(rootStyle.getPropertyValue(name));}

    var spacing = varPx('--spacing');

    // Hover and focus copies. Every `:hover` rule is repeated, just after
    // itself in the same layer and the same conditions, with `.dg-hover` in
    // its place, which weighs the same in the cascade; so an element marked
    // `dg-hover` looks as it would hovered, by the site's own rules. A
    // condition that only asks whether the device can hover is left off the
    // copy, so that it shows on a phone and in print too. Every
    // `:focus-visible` rule is repeated the same way with `.dg-focus`.
    function hoverCopy(text) {
      return text.split(':hover').join('.dg-hover').split(':focus-visible').join('.dg-focus');
    }
    function copied(text) {return text.indexOf(':hover') >= 0 || text.indexOf(':focus-visible') >= 0;}
    function asksOnlyHover(rule) {
      return !!rule.media &&
        /^\(\s*hover\s*:\s*hover\s*\)$/.test((rule.conditionText || rule.media.mediaText).trim());
    }
    function copyHoverRules(group) {
      var rules;
      try {rules = group.cssRules;} catch (e) {return;}
      if (!rules) return;
      for (var i = rules.length - 1; i >= 0; i--) {
        var rule = rules[i];
        if (rule.styleSheet) {
          copyHoverRules(rule.styleSheet);
        } else if (asksOnlyHover(rule)) {
          var at = i + 1;
          Array.prototype.forEach.call(rule.cssRules, function (inner) {
            if (copied(inner.cssText)) group.insertRule(hoverCopy(inner.cssText), at++);
          });
        } else if (rule.selectorText !== undefined) {
          if (copied(rule.cssText)) group.insertRule(hoverCopy(rule.cssText), i + 1);
        } else if (rule.cssRules) {
          copyHoverRules(rule);
        }
      }
    }
    Array.prototype.forEach.call(document.styleSheets, copyHoverRules);

    // The palette, by slug, and the names of its colors, by hex.
    var palette = guide.colors().value, names = guide.colors().byHex;

    // A missing value shows as a question mark, never as something copyable.
    function pxPart(n) {return isNaN(n) ? '?' : copyable(px(n));}

    function named(hex) {return names[hex] ? names[hex] + ' ' + hex : hex;}
    function namedParts(hex) {
      if (!hex) return 'none';
      return names[hex] ? [names[hex] + ' ', copyable(hex)] : [copyable(hex)];
    }

    function weightParts(w) {
      w = parseInt(w, 10);
      var name = w >= 800 ? 'Extra Bold' : w >= 700 ? 'Bold' : w >= 600 ? 'Semibold' : 'Regular';
      return [name + ' ', copyable(w)];
    }

    function ratioOf(lineHeight, fontSize) {
      return String(Math.round(parseFloat(lineHeight) / parseFloat(fontSize) * 100) / 100);
    }

    function firstFamily(s) {return s.fontFamily.split(',')[0].replace(/"/g, '').trim();}

    function side(style, which) {
      var width = parseFloat(style['border' + which + 'Width']);
      if (!width || style['border' + which + 'Style'] === 'none') return {key: 'none', parts: 'none'};
      var hex = toHex(style['border' + which + 'Color']);
      return {key: px(width) + hex, parts: [copyable(px(width)), ' solid '].concat(namedParts(hex))};
    }

    function boxParts(style, prop) {
      var t = px(parseFloat(style[prop + 'Top'])), r = px(parseFloat(style[prop + 'Right'])),
        b = px(parseFloat(style[prop + 'Bottom'])), l = px(parseFloat(style[prop + 'Left']));
      if (t === r && r === b && b === l) return [copyable(t)];
      if (t === b && r === l) return [copyable(t), ' top and bottom, ', copyable(r), ' left and right'];
      return joined([t, r, b, l].map(function (v) {return [copyable(v)];}), ' / ');
    }

    // Describe one computed property of an element in editor terms.
    function describe(el, prop, opts) {
      var s = getComputedStyle(el);
      switch (prop) {
        case 'color':
        case 'backgroundColor': return namedParts(toHex(s[prop]));
        case 'fontWeight': return weightParts(s.fontWeight);
        case 'fontFamily':
          return [copyable(opts.full ? s.fontFamily.replace(/"/g, '') : firstFamily(s))];
        case 'lineHeight': return [copyable(ratioOf(s.lineHeight, s.fontSize))];
        case 'lineHeightPx': return [pxPart(parseFloat(s.lineHeight))];
        case 'letterSpacing': {
          if (s.letterSpacing === 'normal') return 'normal';
          var ls = parseFloat(s.letterSpacing);
          return [copyable(px(ls)), ' (', copyable(Math.round(ls / parseFloat(s.fontSize) * 1000) / 1000 + 'em'), ')'];
        }
        case 'padding': return boxParts(s, 'padding');
        case 'border': {
          var sides = ['Top', 'Right', 'Bottom', 'Left'].map(function (w) {return side(s, w);});
          return sides.every(function (v) {return v.key === sides[0].key;})
            ? sides[0].parts
            : joined(sides.map(function (v) {return v.parts;}), ' / ');
        }
        case 'borderBottom': return side(s, 'Bottom').parts;
        case 'borderTop': return side(s, 'Top').parts;
        case 'outline': {
          var width = parseFloat(s.outlineWidth);
          if (!width || s.outlineStyle === 'none') return 'none';
          return [copyable(px(width)), ' ' + s.outlineStyle + ' '].concat(namedParts(toHex(s.outlineColor)),
            [', ', copyable(px(parseFloat(s.outlineOffset))), ' away from the edge']);
        }
        case 'stroke': return namedParts(toHex(s.stroke));
        case 'textDecorationLine': return s.textDecorationLine.indexOf('underline') >= 0 ? 'underlined' : 'not underlined';
        // A bar along one edge, drawn as an inset shadow ("rgb(…) 3px 0px 0px 0px inset").
        case 'insetEdge': {
          var edge = /^(rgba?\([^)]*\))\s+([\d.]+)px/.exec(s.boxShadow);
          return edge ? [copyable(px(parseFloat(edge[2]))), ' '].concat(namedParts(toHex(edge[1]))) : 'none';
        }
        case 'borderLeft': return side(s, 'Left').parts;
        case 'borderRadius': return [pxPart(parseFloat(s.borderTopLeftRadius))];
        // Width to height, as "3:2".
        case 'aspectRatio': return s.aspectRatio === 'auto' ? 'any shape' : s.aspectRatio.replace(/\s*\/\s*/, ':');
        case 'maxWidth': {
          var w = parseFloat(s.maxWidth);
          return [pxPart(opts.double ? w * 2 : w)];
        }
        default: return [pxPart(parseFloat(s[prop]))];
      }
    }

    document.querySelectorAll('[data-hex]').forEach(function (el) {
      put(el, palette[el.dataset.hex] ? [copyable(palette[el.dataset.hex])] : '?');
    });
    // Example values written into the prose, rather than read from the
    // stylesheet, copy the same way.
    document.querySelectorAll('[data-literal]').forEach(function (el) {
      put(el, [copyable(el.textContent.trim())]);
    });
    document.querySelectorAll('[data-var-px]').forEach(function (el) {
      put(el, [pxPart(varPx(el.dataset.varPx))]);
    });
    document.querySelectorAll('[data-color-name]').forEach(function (el) {
      el.textContent = guide.colors().name[el.dataset.colorName] || '?';
    });
    document.querySelectorAll('[data-space]').forEach(function (el) {
      put(el, [pxPart(spacing * parseFloat(el.dataset.space))]);
    });
    document.querySelectorAll('[data-measure], [data-measure-like]').forEach(function (el) {
      var target = el.dataset.measureLike
        ? guide.standIn(el.dataset.measureLike)
        : document.getElementById(el.dataset.measure);
      put(el, target
        ? describe(target, el.dataset.prop, {full: !!el.dataset.full, double: !!el.dataset.double})
        : '?');
    });

    // What hovering changes about a sample, read from its hover copy, the
    // element of the same id with "-hover" after it.
    var hoverProps = [['backgroundColor', 'background'], ['color', 'text color'], ['border', 'border'],
      ['textDecorationLine', '']];
    document.querySelectorAll('[data-hover-changes]').forEach(function (el) {
      var plain = document.getElementById(el.dataset.hoverChanges);
      var hovered = document.getElementById(el.dataset.hoverChanges + '-hover');
      if (!plain || !hovered) {put(el, '?'); return;}
      // Capitalized where it starts a table cell; mid-sentence, not.
      var starts = !!el.closest('td, th');
      var changes = hoverProps.filter(function (p) {
        return JSON.stringify(describe(plain, p[0], {})) !== JSON.stringify(describe(hovered, p[0], {}));
      }).map(function (p, i) {
        var parts = p[1] ? [p[1] + ' '].concat(describe(hovered, p[0], {})) : [].concat(describe(hovered, p[0], {}));
        if (starts && !i && typeof parts[0] === 'string') parts[0] = parts[0].charAt(0).toUpperCase() + parts[0].slice(1);
        return parts;
      });
      put(el, changes.length ? joined(changes, ', ') : (starts ? 'No change' : 'no change'));
    });

    // Layout values that only exist as stylesheet rules, such as a padding that
    // changes at a breakpoint, are read from the rules themselves. Each style
    // rule is visited with the min-width of every media query around it; rules
    // under any other kind of media condition are skipped, so a value is only
    // ever reported against the screen width it actually starts at.
    function minWidthOf(condition) {
      var m = /^\(\s*(?:min-width\s*:|width\s*>=)\s*([\d.]+)(px|rem)\s*\)$/.exec(condition.trim());
      if (!m) return null;
      return m[2] === 'rem' ? parseFloat(m[1]) * rootPx : parseFloat(m[1]);
    }
    function walkRules(rules, min, visit) {
      Array.prototype.forEach.call(rules, function (rule) {
        if (rule.media && rule.cssRules) {
          var at = minWidthOf(rule.conditionText || rule.media.mediaText);
          if (at !== null) walkRules(rule.cssRules, Math.max(min, at), visit);
        } else if (rule.selectorText !== undefined) {
          visit(rule, min);
          if (rule.cssRules) walkRules(rule.cssRules, min, visit);
        } else if (rule.cssRules) {
          walkRules(rule.cssRules, min, visit);
        }
      });
    }
    var styleRules = [];
    Array.prototype.forEach.call(document.styleSheets, function (sheet) {
      var rules;
      try {rules = sheet.cssRules;} catch (e) {return;}
      walkRules(rules, 0, function (rule, min) {styleRules.push({rule: rule, min: min});});
    });

    // Every value the stylesheet gives `prop` on exactly `selector`, ordered by
    // the screen width it applies from.
    function ruleValues(selector, prop) {
      return styleRules.filter(function (r) {
        return r.rule.style.getPropertyValue(prop) &&
          r.rule.selectorText.split(',').some(function (sel) {return sel.trim() === selector;});
      }).map(function (r) {
        return {min: r.min, value: r.rule.style.getPropertyValue(prop)};
      }).sort(function (x, y) {return x.min - y.min;});
    }
    function ruleValue(selector, prop, at) {
      var values = ruleValues(selector, prop);
      if (!values.length) return NaN;
      var v = at === 'first' ? values[0] : values[values.length - 1];
      return at === 'last-min' ? v.min : lengthPx(v.value);
    }

    document.querySelectorAll('[data-rule-selector]').forEach(function (el) {
      put(el, [pxPart(ruleValue(el.dataset.ruleSelector, el.dataset.ruleProp, el.dataset.ruleAt))]);
    });

    // The wide width: the page container's widest, less its widest padding.
    var pageMax = parseFloat(getComputedStyle(document.getElementById('probe-page')).maxWidth);
    var wideWidth = pageMax - 2 * ruleValue('.ss-container', 'padding-left', 'last');
    document.querySelectorAll('[data-layout="wide"]').forEach(function (el) {
      put(el, [pxPart(el.dataset.double ? wideWidth * 2 : wideWidth)]);
    });

    // Column layouts: each column's share of the space left once the gaps are
    // taken out, which is how an editor's percentage columns divide a row.
    document.querySelectorAll('#column-layouts tr[data-parts]').forEach(function (row) {
      var parts = row.dataset.parts.split(' ').map(Number);
      var total = parts.reduce(function (a, b) {return a + b;}, 0);
      var gap = spacing * parseFloat(row.dataset.gap);
      var room = wideWidth - gap * (parts.length - 1);
      put(row.querySelector('.dg-col-pct'), joined(parts.map(function (p) {
        return [copyable((Math.round(p / total * 1000) / 10) + '%')];
      }), ' / '));
      put(row.querySelector('.dg-col-gap'), [pxPart(gap)]);
      var widths = parts.map(function (p) {return px(room * p / total);});
      put(row.querySelector('.dg-col-px'),
        widths.every(function (w) {return w === widths[0];})
          ? [widths.length + ' × ', copyable(widths[0])]
          : joined(widths.map(function (w) {return [copyable(w)];}), ' / '));
    });

    // Breakpoints. Each one the table names must be a width the stylesheet
    // really changes at; if one stops being so, the row says the guide is out
    // of date rather than quietly describing a change that no longer happens.
    document.querySelectorAll('#breakpoints tr[data-bp]').forEach(function (row) {
      var bp = parseFloat(row.dataset.bp);
      var used = styleRules.some(function (r) {return r.min === bp;});
      if (!used) {
        var warn = document.createElement('p');
        warn.className = 'dg-note';
        warn.textContent = 'The stylesheet no longer changes anything at ' + bp + 'px. This row needs updating.';
        row.lastElementChild.appendChild(warn);
      }
    });
    var viewport = document.getElementById('dg-viewport');
    function showViewport() {
      if (!viewport) return;
      var w = document.documentElement.clientWidth, name = '';
      document.querySelectorAll('#breakpoints tr[data-from]').forEach(function (row) {
        var from = parseFloat(row.dataset.from), to = row.dataset.to ? parseFloat(row.dataset.to) : Infinity;
        var here = w >= from && w <= to;
        row.classList.toggle('dg-current', here);
        if (here) name = row.children[1].textContent;
      });
      viewport.textContent = 'You are viewing this page at ' + w + 'px wide: the ' + name.toLowerCase() + ' layout.';
    }
    // The space beside a centered column, on the reader's screen and on a large
    // one: whatever the screen leaves over, but never less than the page edge.
    var edges = ruleValues('.ss-container', 'padding-left');
    function sideSpace(screen, width) {
      var edge = 0;
      edges.forEach(function (e) {if (e.min <= screen) edge = lengthPx(e.value);});
      return Math.max(edge, (screen - width) / 2);
    }
    var readingWidth = parseFloat(getComputedStyle(document.getElementById('probe-reading')).maxWidth);
    var sideNote = document.getElementById('dg-side-space');
    function showSideSpace() {
      if (!sideNote) return;
      var w = document.documentElement.clientWidth, big = 1920;
      sideNote.textContent = 'On your screen, which is ' + w + 'px wide, a reading-width column has ' +
        px(sideSpace(w, readingWidth)) + ' of space on each side, and a wide-width column has ' +
        px(sideSpace(w, wideWidth)) + '. On a ' + big + 'px monitor, the same columns would have ' +
        px(sideSpace(big, readingWidth)) + ' and ' + px(sideSpace(big, wideWidth)) + '.';
    }
    function showScreen() {showViewport(); showSideSpace();}
    showScreen();
    window.addEventListener('resize', showScreen);

    // Text style specifications, from the specimens. Sizes come from the type
    // scale variables, because a specimen's own size depends on the width of
    // the screen it is being viewed on.
    document.querySelectorAll('.dg-specimen').forEach(function (spec) {
      var el = spec.querySelector('.dg-specimen-sample > *');
      if (el.tagName === 'P' && el.firstElementChild && el.firstElementChild.tagName === 'SMALL') {
        el = el.firstElementChild;
      }
      var s = getComputedStyle(el);
      var size = [pxPart(varPx(spec.dataset.size))];
      if (spec.dataset.sizeMobile) size.push(' (', pxPart(varPx(spec.dataset.sizeMobile)), ' on phones)');
      var spaceAfter = parseFloat(getComputedStyle(spec.querySelector('.dg-specimen-sample > *')).marginBottom);
      var items = [
        ['font ', copyable(firstFamily(s))],
        ['weight '].concat(weightParts(s.fontWeight), s.fontStyle === 'italic' ? [', italic'] : []),
        ['size '].concat(size),
        ['line height ', copyable(ratioOf(s.lineHeight, s.fontSize))],
        ['color '].concat(namedParts(toHex(s.color))),
        spaceAfter ? ['bottom margin ', copyable(px(spaceAfter))] : 'no bottom margin'
      ];
      var line = document.createElement('p');
      line.className = 'dg-spec';
      var label = document.createElement('strong');
      label.textContent = spec.dataset.label + ': ';
      line.appendChild(label);
      items.forEach(function (parts) {
        var span = document.createElement('span');
        put(span, parts);
        line.appendChild(span);
      });
      // Only the sample text is hidden from assistive technology; the
      // specification under it, copy buttons included, is not.
      spec.appendChild(line);
    });

    // Contrast, per WCAG 2.
    function luminance(hex) {
      var c = [1, 3, 5].map(function (i) {
        var v = parseInt(hex.substr(i, 2), 16) / 255;
        return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
      });
      return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    }
    function contrast(a, b) {
      var x = luminance(a), y = luminance(b);
      return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
    }
    function level(r) {return r >= 4.5 ? 'any' : r >= 3 ? 'large' : 'avoid';}
    var levelText = {any: '✓ Any text', large: '◐ Large text', avoid: '✗ Avoid'};
    function fmtRatio(r) {return (Math.round(r * 10) / 10) + ':1';}

    var matrix = document.getElementById('contrast-matrix');
    if (matrix) contrastMatrix(matrix);
    function contrastMatrix(matrix) {
    var fgs = matrix.dataset.fg.split(' '), bgs = matrix.dataset.bg.split(' ');
    var thead = matrix.createTHead().insertRow();
    var corner = document.createElement('th');
    corner.textContent = 'Text ↓ / Background →';
    corner.scope = 'col';
    thead.appendChild(corner);
    bgs.forEach(function (bg) {
      var th = document.createElement('th');
      th.scope = 'col';
      th.textContent = names[palette[bg]] || bg;
      thead.appendChild(th);
    });
    var tbody = matrix.createTBody();
    fgs.forEach(function (fg) {
      var row = tbody.insertRow();
      var th = document.createElement('th');
      th.scope = 'row';
      th.textContent = names[palette[fg]] || fg;
      row.appendChild(th);
      bgs.forEach(function (bg) {
        var td = row.insertCell();
        if (fg === bg || !palette[fg] || !palette[bg]) {td.textContent = '—'; return;}
        var r = contrast(palette[fg], palette[bg]), lv = level(r);
        var cell = document.createElement('div');
        cell.className = 'dg-cell';
        cell.style.background = palette[bg];
        cell.style.color = palette[fg];
        cell.innerHTML = '<span class="dg-cell-sample" aria-hidden="true">Aa</span><span class="dg-cell-ratio"></span>';
        cell.lastChild.textContent = fmtRatio(r);
        td.appendChild(cell);
        var verdict = document.createElement('span');
        verdict.className = 'dg-verdict';
        verdict.dataset.level = lv;
        verdict.textContent = levelText[lv];
        td.appendChild(verdict);
      });
    });
    }

    // Checks on the section samples, measured from the rendered samples.
    function backgroundOf(el) {
      for (; el; el = el.parentElement) {
        var hex = toHex(getComputedStyle(el).backgroundColor);
        if (hex) return hex;
      }
      return '#FFFFFF';
    }
    function isLarge(s) {
      var size = parseFloat(s.fontSize), weight = parseInt(s.fontWeight, 10);
      return size >= 24 || (size >= 18.66 && weight >= 700);
    }
    document.querySelectorAll('.dg-panel').forEach(function (panel) {
      var list = document.createElement('ul');
      list.className = 'dg-checks';
      panel.querySelectorAll('[data-check]').forEach(function (el) {
        var s = getComputedStyle(el);
        var fg = toHex(s.color);
        var bg = el.dataset.checkOwnBg ? toHex(s.backgroundColor) : backgroundOf(el.parentElement);
        var r = contrast(fg, bg), lv = level(r);
        var ok = lv === 'any' || (lv === 'large' && isLarge(s));
        var li = document.createElement('li');
        li.textContent = (ok ? '✓ ' : '✗ ') + el.dataset.check + ': ' + named(fg) + ' on ' + named(bg) +
          ', ' + fmtRatio(r) + (ok ? ', passes' : ', fails');
        list.appendChild(li);
      });
      panel.parentElement.appendChild(list);
    });

    // What the build panels (guide-build.js) read: how a computed value is
    // described, and the lengths and rules the stylesheet gives.
    guide.describe = describe;
    guide.namedParts = namedParts;
    guide.weightParts = weightParts;
    guide.ratioOf = ratioOf;
    guide.varPx = varPx;
    guide.lengthPx = lengthPx;
    guide.ruleValue = ruleValue;
    guide.contrast = contrast;
    guide.wideWidth = wideWidth;
  };
})();
