// How to build what the design pages show, three ways: in WordPress, from
// the steps the page writes (with every color and size in them worked out
// against what WordPress's editors can pick); in HTML on SciStarter's own
// pages, from the sample itself; and in CSS on any other site, from what the
// browser computes for the sample. Only the WordPress steps are written by
// hand; the HTML and the CSS are read from the samples, so they can't drift
// from them. Also the report of where WordPress's theme and the site differ.
// Run by `designGuide.start()` (guide.js), after guide-measure.js.
//
// A page asks for a panel with
//
//   <div class="dg-build" data-sample="spec-btn-primary" data-css-name=".button"
//     data-what="a primary button" data-block="core/button">
//     <ol> ...the WordPress steps... </ol>
//   </div>
//
// `data-what` names what is built, where a section has more than one panel;
// `data-summary` replaces the panel's whole title, for steps that build
// nothing (how to pick a color).
// `data-sample` names the samples (ids, space-separated) whose HTML is shown;
// the first is the one the CSS describes, under `data-css-name`.
// `data-css-parts` adds rules for parts inside it, as "selector=id;...".
// `data-css-size` names the samples (ids) whose width and height are part of
// their look, as a dot's are. `data-css-note` adds a sentence to the CSS's.
// `data-component` names the hydra component that draws it, where one does.
// `data-html="none"` or `data-css="none"` leaves that way out, where it means
// nothing (a rule about where things go has no HTML of its own).
// `data-css="rules"` gives, in place of what the browser computes for the
// sample, the site's own rules for the classes in its HTML: for a component
// whose layout changes with the screen.
// A hand-written step marked `data-typed` types a spacing size, as a
// `data-wp` step for padding, margin or block spacing does; any such step
// adds, once, under the steps, how to type one.
//
// In the WordPress steps, and anywhere else on a page:
//
//   <span data-wp-color="primary-action"></span>  a site color, as an editor picks it
//   <span data-wp-pick="primary-action"></span>   the same, without the color's name
//   <span data-wp-size="--text-base"></span>       a site text size, as an editor picks it
//   <span data-wp-block="Group"></span>            nothing worked out; just a block's name, styled
//
(function () {
  'use strict';
  var guide = window.designGuide;
  var toHex = guide.toHex, px = guide.px, copyable = guide.copyable, put = guide.put;

  // ---------------------------------------------------------------- WordPress

  var ROOT_PX = 16;
  function remPx(value) {
    value = String(value).trim();
    if (value.slice(-3) === 'rem') return parseFloat(value) * ROOT_PX;
    if (value.slice(-2) === 'px') return parseFloat(value);
    if (/^[\d.]+$/.test(value)) return parseFloat(value);
    return NaN;
  }

  // WordPress's settings made easy to ask: its palette by hex and by slug,
  // and its font sizes in pixels. Values in theme styles are often
  // "var(--wp--preset--color--primary)", which `resolve` turns into what
  // they name.
  function readSettings(wp) {
    var byHex = {}, bySlug = {};
    (wp.palette || []).forEach(function (entry) {
      var hex = toHex(entry.color);
      var color = {slug: entry.slug, name: entry.name, hex: hex};
      bySlug[entry.slug] = color;
      if (hex && !byHex[hex]) byHex[hex] = color;
    });
    var sizes = (wp.font_sizes || []).map(function (entry) {
      return {slug: entry.slug, name: entry.name, px: remPx(entry.size)};
    }).filter(function (size) {return !isNaN(size.px);});
    function resolve(value) {
      if (value === undefined || value === null) return null;
      var m = /^var\(--wp--preset--(color|font-size)--([a-z0-9-]+)\)$/.exec(String(value).trim());
      // A plain value: a color only where it is written as one.
      if (!m) {
        var text = String(value).trim();
        return {raw: text, px: remPx(text), hex: /^(#|rgb|hsl)/i.test(text) ? toHex(text) : null};
      }
      if (m[1] === 'color') {
        var color = bySlug[m[2]];
        return color ? {color: color, hex: color.hex} : {raw: value};
      }
      var size = sizes.filter(function (s) {return s.slug === m[2];})[0];
      return size ? {size: size, px: size.px} : {raw: value, missing: m[2]};
    }
    var fonts = (wp.font_families || []).map(function (family) {return family.name;});
    return {
      wp: wp, byHex: byHex, bySlug: bySlug, sizes: sizes, fonts: fonts, resolve: resolve,
      customColor: wp.custom_color !== false, lineHeight: !!wp.line_height
    };
  }

  // A site color as an editor picks it: the palette's own swatch where the
  // palette has exactly this color, else the hex typed as a custom color,
  // saying why.
  // `bare` leaves out the site's name for it, where that is said already.
  function colorParts(settings, slug, bare) {
    var colors = guide.colors();
    var hex = colors.value[slug];
    if (!hex) return '?';
    var site = bare ? '' : colors.name[slug] + ', ';
    var custom = [site + (bare ? 'type the custom color ' : 'typed as the custom color '), copyable(hex)];
    if (!settings) return custom;
    var match = settings.byHex[hex];
    if (match) return [site + 'the palette’s ', strong(match.name), ' (', copyable(hex), ')'];
    var namesake = settings.bySlug[slug];
    custom.push(namesake
      ? ' (not the palette’s ' + namesake.name + ', ' + namesake.hex + ')'
      : ' (the palette doesn’t have it)');
    if (!settings.customColor) custom.push('. WordPress allows no custom colors, so ask for it to be added to the palette');
    return custom;
  }

  // The WordPress size nearest to a site size, by pixels.
  function nearestSize(settings, sitePx) {
    var best = null;
    settings.sizes.forEach(function (size) {
      if (!best || Math.abs(size.px - sitePx) < Math.abs(best.px - sitePx)) best = size;
    });
    return best;
  }

  // A site text size as an editor picks it: WordPress offers only its own
  // sizes, so the nearest of them, saying how far off it is.
  function sizeParts(settings, variable) {
    var sitePx = guide.varPx(variable);
    if (isNaN(sitePx)) return '?';
    if (!settings || !settings.sizes.length) return ['font size ', copyable(px(sitePx))];
    var size = nearestSize(settings, sitePx);
    var parts = ['size ', strong(size.name), ' (' + px(size.px) + ')'];
    if (Math.abs(size.px - sitePx) >= 0.5) {
      parts.push(', WordPress’s nearest to the site’s ' + px(sitePx));
    }
    return parts;
  }

  function strong(text) {return {strong: text};}

  // `put` with one more kind of part: {strong: text}.
  function putParts(el, parts) {
    el.replaceChildren();
    [].concat(parts).forEach(function (part) {
      if (typeof part === 'string') el.appendChild(document.createTextNode(part));
      else if (part.strong !== undefined) {
        var b = document.createElement('strong');
        b.textContent = part.strong;
        el.appendChild(b);
      } else el.appendChild(guide.copyButton(part.copy));
    });
  }

  // ------------------------------------------------- WordPress settings

  // Each setting a step can ask an editor to make: where WordPress keeps it,
  // what of a sample it copies, and where the theme keeps its default for it
  // (in theme.json's styles, for a block or an element). The only place the
  // guide names WordPress's panels, so that a panel WordPress renames is
  // renamed here once.
  //
  //   <li data-wp="background" data-of="spec-btn-primary"></li>
  //
  // copies the sample's background into a step. In place of data-of, a step
  // may give data-of-like (a stand-in, as data-measure-like), data-color (a
  // site color's slug), data-var (a site variable: a text size, or a length),
  // data-units (spacing units, as data-space counts them) or data-guide (a
  // length guide-measure.js works out, such as wideWidth). data-block (on the step, or on its panel)
  // names the block the step is for, such as core/button, so that a setting
  // the theme already gives that block says so.
  var SETTINGS = {
    // A paragraph's own color, from the theme, beats the color it would
    // inherit from a Group around it: `overriddenBy` names that block.
    'text-color': {path: 'Styles › Color › Text', kind: 'color', prop: 'color', theme: 'color.text', inherits: true,
      overriddenBy: 'core/paragraph'},
    'background': {path: 'Styles › Color › Background', kind: 'color', prop: 'backgroundColor', theme: 'color.background'},
    'link-color': {path: 'Styles › Color › Link', kind: 'color', prop: 'color', theme: 'elements.link.color.text',
      inherits: true},
    // `themeAlso`: where else, from the styles' top, the theme may give it.
    'heading-color': {path: 'Styles › Color › Heading', kind: 'color', prop: 'color',
      theme: 'elements.heading.color.text', inherits: true, themeAlso: ['blocks.core/heading.color.text']},
    'link-hover': {path: 'Styles › Color › Link, Hover tab', kind: 'color', prop: 'color',
      theme: 'elements.link.:hover.color.text', inherits: true},
    'border': {path: 'Styles › Border & Shadow › Border', kind: 'border', prop: 'border', theme: 'border'},
    // `side`: a border on one side alone.
    'border-bottom': {path: 'Styles › Border & Shadow › Border, bottom side only (unlink the sides first)',
      kind: 'border', side: 'Bottom', theme: 'border.bottom'},
    'border-top': {path: 'Styles › Border & Shadow › Border, top side only (unlink the sides first)',
      kind: 'border', side: 'Top', theme: 'border.top'},
    'border-left': {path: 'Styles › Border & Shadow › Border, left side only (unlink the sides first)',
      kind: 'border', side: 'Left', theme: 'border.left'},
    'radius': {path: 'Styles › Border & Shadow › Radius', kind: 'length', prop: 'borderTopLeftRadius',
      theme: 'border.radius'},
    // `typed`: a spacing control, which offers WordPress's own steps until
    // switched to a size of your own.
    'padding': {path: 'Styles › Dimensions › Padding', kind: 'sides', prop: 'padding', theme: 'spacing.padding',
      typed: true},
    'padding-block': {path: 'Styles › Dimensions › Padding, top and bottom (unlink the sides first)',
      kind: 'length', prop: 'paddingTop', theme: 'spacing.padding.top', typed: true},
    'margin-top': {path: 'Styles › Dimensions › Margin, top', kind: 'length', prop: 'marginTop',
      theme: 'spacing.margin.top', typed: true},
    'margin-bottom': {path: 'Styles › Dimensions › Margin, bottom', kind: 'length', prop: 'marginBottom',
      theme: 'spacing.margin.bottom', typed: true},
    'block-spacing': {path: 'Styles › Dimensions › Block spacing', kind: 'length', prop: 'columnGap',
      theme: 'spacing.blockGap', typed: true},
    'font': {path: 'Styles › Typography › Font', kind: 'font', prop: 'fontFamily', theme: 'typography.fontFamily',
      inherits: true},
    'size': {path: 'Styles › Typography › Size', kind: 'size', prop: 'fontSize', theme: 'typography.fontSize',
      inherits: true},
    'appearance': {path: 'Styles › Typography › Appearance', kind: 'weight', prop: 'fontWeight',
      theme: 'typography.fontWeight', inherits: true},
    'letter-case': {path: 'Styles › Typography › Letter case', kind: 'case', prop: 'textTransform',
      theme: 'typography.textTransform', inherits: true},
    'letter-spacing': {path: 'Styles › Typography › Letter spacing', kind: 'length', prop: 'letterSpacing',
      theme: 'typography.letterSpacing', inherits: true},
    // Hover looks a block can't set: WordPress's theme gives them, to every
    // block of a kind.
    'hover-background': {path: 'Background on hover', kind: 'color', prop: 'backgroundColor',
      theme: ':hover.color.background', themeOnly: true},
    'hover-text': {path: 'Text color on hover', kind: 'color', prop: 'color', theme: ':hover.color.text',
      themeOnly: true},
    // Settings WordPress's theme may withhold from editors: `allowedBy` names
    // the flag, in the settings readSettings makes, that says whether it does.
    'line-height': {path: 'Styles › Typography › Line height', kind: 'ratio', prop: 'lineHeight',
      theme: 'typography.lineHeight', inherits: true, allowedBy: 'lineHeight'},
    // `layout`: kept in the theme's layout settings, not its styles.
    'aspect-ratio': {path: 'Settings › Aspect ratio (or, in the toolbar, Crop › Aspect ratio)', kind: 'aspect',
      prop: 'aspectRatio', theme: null},
    'content-width': {path: 'Settings › Layout › Content width', kind: 'length', prop: 'maxWidth',
      layout: 'contentSize', hint: 'It appears once “Inner blocks use content width” is on'},
    'wide-width': {path: 'Wide width (toolbar › Align)', kind: 'length', prop: 'maxWidth',
      layout: 'wideSize', themeOnly: true},
    'width': {path: 'Settings › Width', kind: 'length', prop: 'width', theme: null}
  };
  // Blocks that hold others, whose text color their paragraphs inherit.
  var CONTAINERS = ['core/group', 'core/columns', 'core/column', 'core/media-text', 'core/cover'];
  // The element whose style the theme gives each block, behind the block's own.
  var ELEMENT_OF = {'core/button': 'button', 'core/heading': 'heading'};
  // Said once under any steps that type a spacing size.
  var TYPED = 'Padding, margin and block spacing start as a slider of WordPress’s own steps. To type a size ' +
    'instead, click the sliders icon beside the control (“Set custom size”).';

  var WEIGHTS = {100: 'Thin', 200: 'Extra Light', 300: 'Light', 400: 'Regular', 500: 'Medium', 600: 'Semi Bold',
    700: 'Bold', 800: 'Extra Bold', 900: 'Black'};
  var CASES = {uppercase: 'Uppercase', lowercase: 'Lowercase', capitalize: 'Capitalize', none: 'none (“—”)'};

  function dig(object, path) {
    return path.split('.').reduce(function (at, key) {return at && at[key];}, object);
  }

  // What the theme gives a block for a setting, unset by the editor: the
  // block's own style, else its element's, else, for what text inherits,
  // the page's.
  function themeDefault(settings, block, setting) {
    if (settings && setting.layout) return (settings.wp.layout || {})[setting.layout];
    if (!settings || !setting.theme) return undefined;
    var styles = settings.wp.styles || {};
    var places = [(styles.blocks || {})[block], (styles.elements || {})[ELEMENT_OF[block]]];
    if (setting.inherits) places.push(styles);
    for (var i = 0; i < places.length; i++) {
      var value = places[i] && dig(places[i], setting.theme);
      if (value !== undefined && value !== null) return value;
    }
    for (var j = 0; j < (setting.themeAlso || []).length; j++) {
      var also = dig(styles, setting.themeAlso[j]);
      if (also !== undefined && also !== null) return also;
    }
    if (setting.theme.indexOf('elements.link') === 0 && setting.inherits) {
      return dig(styles, setting.theme);
    }
    return undefined;
  }

  // The sample a step copies, as computed, or the value it names.
  function wanted(step, setting) {
    var d = step.dataset;
    if (d.color) return {hex: guide.colors().value[d.color]};
    if (d.units) return {px: parseFloat(d.units) * guide.varPx('--spacing')};
    if (d.guide) return {px: guide[d.guide]};
    if (d.var) {
      var v = guide.varPx(d.var);
      return setting.kind === 'size' ? {px: v, variable: d.var} : {px: v};
    }
    var el = d.of ? document.getElementById(d.of) : d.ofLike ? guide.standIn(d.ofLike) : null;
    if (!el) return null;
    var s = getComputedStyle(el);
    switch (setting.kind) {
      case 'color': return {hex: toHex(s[setting.prop])};
      case 'border': {
        var side = setting.side || 'Top';
        return {
          px: parseFloat(s['border' + side + 'Width']), style: s['border' + side + 'Style'],
          hex: toHex(s['border' + side + 'Color'])
        };
      }
      case 'sides': return {sides: ['Top', 'Right', 'Bottom', 'Left'].map(function (side) {
        return parseFloat(s[setting.prop + side]);
      })};
      case 'font': return {family: s.fontFamily.split(',')[0].replace(/["']/g, '').trim()};
      case 'weight': return {weight: parseInt(s.fontWeight, 10), italic: s.fontStyle === 'italic'};
      case 'case': return {transform: s.textTransform};
      case 'ratio': return {ratio: parseFloat(guide.ratioOf(s.lineHeight, s.fontSize))};
      case 'aspect': return {aspect: s.aspectRatio.replace(/\s*\/\s*/, ':')};
      default: return {px: parseFloat(s[setting.prop]) || 0};
    }
  }

  // A color, for a step: the site's name for it and how an editor picks it.
  function colorFor(settings, hex) {
    var colors = guide.colors();
    var slug = Object.keys(colors.value).filter(function (k) {return colors.value[k] === hex;})[0];
    if (slug) return colorParts(settings, slug);
    var match = settings && settings.byHex[hex];
    return match ? ['the palette’s ', strong(match.name), ' (', copyable(hex), ')'] : ['the custom color ', copyable(hex)];
  }

  function sidesText(sides) {
    var v = sides.map(px);
    if (v[0] === v[1] && v[1] === v[2] && v[2] === v[3]) return [v[0] + ' on every side'];
    if (v[0] === v[2] && v[1] === v[3]) return [v[0] + ' top and bottom, ' + v[1] + ' left and right'];
    return ['top ' + v[0] + ', right ' + v[1] + ', bottom ' + v[2] + ', left ' + v[3]];
  }

  // The parts a step shows for what it wants, and whether the theme already
  // gives just that.
  function stepParts(settings, setting, want, theme) {
    var resolved = settings && theme !== undefined && typeof theme !== 'object' ? settings.resolve(theme) : null;
    switch (setting.kind) {
      case 'color':
        if (!want.hex) return {parts: ['none (leave it unset)']};
        // Where no block can set it, there is nothing to pick: just the color.
        return {parts: setting.themeOnly ? hexCell(want.hex) : colorFor(settings, want.hex),
          same: !!resolved && resolved.hex === want.hex};
      case 'size': {
        var sitePx = want.px;
        if (!settings || !settings.sizes.length) return {parts: [copyable(px(sitePx))]};
        var size = nearestSize(settings, sitePx);
        var parts = [strong(size.name), ' (' + px(size.px) + ')'];
        if (Math.abs(size.px - sitePx) >= 0.5) parts.push(', WordPress’s nearest to the site’s ' + px(sitePx));
        return {parts: parts, same: !!resolved && Math.abs(resolved.px - size.px) < 0.5};
      }
      case 'font': {
        var offered = !settings || settings.fonts.indexOf(want.family) >= 0;
        var p = [strong(want.family)];
        if (!offered) p.push(' (WordPress’s theme doesn’t offer it: ask for it to be added)');
        var themeFont = typeof theme === 'string' ? theme.replace(/^var\(--wp--preset--font-family--([\w-]+)\)$/, '$1') : '';
        return {parts: p, same: themeFont.toLowerCase() === want.family.toLowerCase()};
      }
      case 'weight': {
        var name = (WEIGHTS[want.weight] || String(want.weight)) + (want.italic ? ' Italic' : '');
        var themeWeight = theme === 'bold' ? 700 : theme === 'normal' ? 400 : parseInt(theme, 10);
        return {parts: [strong(name)], same: themeWeight === want.weight ||
          (theme === undefined && want.weight === 400 && !want.italic)};
      }
      case 'case':
        return {parts: [strong(CASES[want.transform] || want.transform)],
          same: (theme || 'none') === want.transform};
      case 'aspect':
        return {parts: [strong(want.aspect)]};
      case 'ratio':
        return {parts: [copyable(String(want.ratio))],
          same: theme !== undefined && Math.abs(parseFloat(theme) - want.ratio) < 0.01};
      case 'border':
        if (!want.px || want.style === 'none') return {parts: ['none (leave it unset)']};
        return {parts: [copyable(px(want.px)) , ', ' + want.style + ', '].concat(colorFor(settings, want.hex))};
      case 'sides': {
        var same = false;
        if (theme && typeof theme === 'object') {
          var t = ['top', 'right', 'bottom', 'left'].map(function (k) {return remPx(theme[k] || '0');});
          same = t.every(function (v, i) {return Math.abs(v - want.sides[i]) < 0.5;});
        }
        return {parts: sidesText(want.sides), same: same};
      }
      default:
        return {parts: [copyable(px(want.px))], same: !!resolved && Math.abs(resolved.px - want.px) < 0.5};
    }
  }

  function fillSteps(settings) {
    document.querySelectorAll('[data-wp]').forEach(function (step) {
      var setting = SETTINGS[step.dataset.wp];
      if (!setting) {
        step.textContent = 'Unknown WordPress setting “' + step.dataset.wp + '”';
        return;
      }
      var holder = step.closest('[data-block]');
      var block = step.dataset.block || (holder && holder.dataset.block);
      var want = wanted(step, setting);
      var lead = document.createElement('span');
      lead.className = 'dg-setting';
      lead.textContent = setting.path;
      var rest = document.createElement('span');
      if (!want) {
        putParts(rest, [': ?']);
      } else {
        var got = stepParts(settings, setting, want, themeDefault(settings, block, setting));
        var parts = [': '].concat(got.parts);
        if (setting.hint && !got.same) parts.push('. ' + setting.hint);
        var withheld = setting.allowedBy && settings && !settings[setting.allowedBy];
        if (got.same) parts.push('. The theme already does this, so there’s nothing to set');
        else if (setting.themeOnly || withheld) {
          var given = settings && settings.resolve(themeDefault(settings, block, setting));
          parts.push('. ' + (withheld ? 'WordPress’s theme doesn’t let blocks set this' : 'No block can set this') +
            (given ? ': the theme makes it ' + (given.hex || given.raw) : ': the theme decides it'));
        } else if (setting.typed) step.dataset.typed = '';
        if (setting.overriddenBy && CONTAINERS.indexOf(block) >= 0 && settings) {
          var own = settings.resolve(dig((settings.wp.styles.blocks || {})[setting.overriddenBy], 'color.text'));
          if (own && own.hex && own.hex !== want.hex) {
            parts.push('. Paragraphs don’t follow this: WordPress’s theme colors them ' + own.hex + ' itself, ' +
              'so set each Paragraph’s text color too');
          }
        }
        putParts(rest, parts);
      }
      var note = step.innerHTML.trim();
      step.replaceChildren(lead, rest);
      if (note) {
        var extra = document.createElement('span');
        extra.innerHTML = '. ' + note;
        step.appendChild(extra);
      }
      if (!/[.!?]$/.test(step.textContent.trim())) step.appendChild(document.createTextNode('.'));
    });
  }

  function fillWordPressValues(settings) {
    fillSteps(settings);
    document.querySelectorAll('[data-wp-color]').forEach(function (el) {
      putParts(el, colorParts(settings, el.dataset.wpColor));
    });
    document.querySelectorAll('[data-wp-pick]').forEach(function (el) {
      putParts(el, colorParts(settings, el.dataset.wpPick, true));
    });
    document.querySelectorAll('[data-wp-size]').forEach(function (el) {
      putParts(el, sizeParts(settings, el.dataset.wpSize));
    });
    document.querySelectorAll('[data-wp-block]').forEach(function (el) {
      el.classList.add('dg-block-name');
      el.textContent = el.dataset.wpBlock;
    });
  }

  // ---------------------------------------------------------------- HTML

  var INLINE = ['A', 'ABBR', 'B', 'BR', 'CODE', 'EM', 'I', 'IMG', 'LABEL', 'S', 'SMALL', 'SPAN', 'STRONG',
    'SUB', 'SUP', 'TIME', 'U', 'svg', 'SVG', 'INPUT'];
  function isInline(node) {
    return node.nodeType === 3 || (node.nodeType === 1 && INLINE.indexOf(node.tagName) >= 0);
  }

  // The sample as a page of the site would have it: none of the guide's own
  // scaffolding (ids, data attributes, dg- classes, the hover copies' tab
  // stops), and each icon as a note of which one it is.
  function cleaned(el) {
    var copy = el.cloneNode(true);
    [copy].concat(Array.prototype.slice.call(copy.querySelectorAll('*'))).forEach(function (node) {
      if (node.tagName && node.tagName.toLowerCase() === 'svg' && node.dataset.icon) {
        var name = node.dataset.icon;
        node.replaceChildren(document.createComment(' the ' + name + ' icon, from the Icon guide '));
        Array.prototype.slice.call(node.attributes).forEach(function (attr) {
          if (attr.name !== 'class' && attr.name !== 'aria-hidden') node.removeAttribute(attr.name);
        });
        return;
      }
      Array.prototype.slice.call(node.attributes || []).forEach(function (attr) {
        if (attr.name === 'id' || attr.name.indexOf('data-') === 0 ||
          (attr.name === 'tabindex' && attr.value === '-1')) node.removeAttribute(attr.name);
      });
      if (node.classList) {
        Array.prototype.slice.call(node.classList).forEach(function (c) {
          if (c.indexOf('dg-') === 0) node.classList.remove(c);
        });
        if (!node.classList.length) node.removeAttribute('class');
      }
    });
    return copy;
  }

  function openTag(el) {
    var attrs = Array.prototype.map.call(el.attributes, function (attr) {
      return attr.value === '' ? ' ' + attr.name : ' ' + attr.name + '="' + attr.value.replace(/"/g, '&quot;') + '"';
    }).join('');
    return '<' + el.tagName.toLowerCase() + attrs + '>';
  }
  var VOID = ['AREA', 'BR', 'COL', 'EMBED', 'HR', 'IMG', 'INPUT', 'LINK', 'META', 'SOURCE', 'TRACK', 'WBR'];

  // Indented HTML: an element holding only text and inline elements stays on
  // one line, as it reads; anything else opens onto lines of its own.
  function serialize(node, depth) {
    var pad = new Array(depth + 1).join('  ');
    if (node.nodeType === 3) {
      var text = node.textContent.replace(/\s+/g, ' ').trim();
      return text ? pad + text : '';
    }
    if (node.nodeType === 8) return pad + '<!--' + node.textContent + '-->';
    if (node.nodeType !== 1) return '';
    if (VOID.indexOf(node.tagName) >= 0) return pad + openTag(node);
    var children = Array.prototype.slice.call(node.childNodes);
    var close = '</' + node.tagName.toLowerCase() + '>';
    if (children.every(function (c) {return isInline(c) || c.nodeType === 8;})) {
      var inner = node.innerHTML.replace(/\s+/g, ' ').trim();
      var line = pad + openTag(node) + inner + close;
      // A long run of several elements reads better one to a line.
      var elements = children.filter(function (c) {return c.nodeType === 1;}).length;
      var text = children.some(function (c) {return c.nodeType === 3 && c.textContent.trim();});
      if (line.length <= 100 || elements < 2 || text) return line;
    }
    var lines = children.map(function (c) {return serialize(c, depth + 1);}).filter(Boolean);
    return [pad + openTag(node)].concat(lines, [pad + close]).join('\n');
  }

  function htmlOf(ids) {
    return ids.map(function (id) {
      var el = document.getElementById(id);
      return el ? serialize(cleaned(el), 0) : '<!-- ' + id + ' is missing from this page -->';
    }).join('\n');
  }

  // ---------------------------------------------------------------- CSS

  function colorValue(css) {
    var hex = toHex(css);
    if (!hex) return null;
    var name = guide.colors().byHex[hex];
    return hex + (name ? ' /* ' + name + ' */' : '');
  }
  function lengths(s, prop) {
    var v = ['Top', 'Right', 'Bottom', 'Left'].map(function (side) {return px(parseFloat(s[prop + side]));});
    if (v[0] === v[1] && v[1] === v[2] && v[2] === v[3]) return v[0];
    if (v[0] === v[2] && v[1] === v[3]) return v[0] + ' ' + v[1];
    return v.join(' ');
  }
  function borderSide(s, side) {
    var width = parseFloat(s['border' + side + 'Width']);
    if (!width || s['border' + side + 'Style'] === 'none') return 'none';
    return px(width) + ' ' + s['border' + side + 'Style'] + ' ' + colorValue(s['border' + side + 'Color']);
  }

  // The declarations that make an element look as it does: those that do
  // something, each as the browser computes it.
  // An element's own display: a sample laid out in a row or a grid of
  // samples is made a block by it, so a copy says what the site's classes
  // make it. The copy goes in a plain block beside the sample, inside the
  // same ancestors, so that rules scoped by them (#finder-page …) still
  // reach it.
  function ownDisplay(el) {
    var holder = document.createElement('div');
    holder.style.cssText = 'display:block; position:absolute; visibility:hidden;';
    holder.setAttribute('aria-hidden', 'true');
    var copy = el.cloneNode(false);
    copy.removeAttribute('id');
    holder.appendChild(copy);
    el.after(holder);
    var display = getComputedStyle(copy).display;
    holder.remove();
    return display;
  }

  // A grid's columns as shares of its width, which is what they are, rather
  // than the pixels they come to at the width the sample happens to have.
  function tracks(columns) {
    var widths = columns.split(' ').map(parseFloat);
    if (widths.some(isNaN)) return columns;
    var smallest = Math.min.apply(null, widths);
    var shares = widths.map(function (w) {return Math.round(w / smallest * 4) / 4;});
    if (shares.every(function (f) {return f === 1;})) return 'repeat(' + widths.length + ', minmax(0, 1fr))';
    return shares.map(function (f) {return 'minmax(0, ' + f + 'fr)';}).join(' ');
  }

  // Whether an element has words of its own, rather than only holding
  // elements that do: text styles are written only for those, since the rest
  // merely pass them on.
  function hasText(el) {
    return Array.prototype.some.call(el.childNodes, function (c) {return c.nodeType === 3 && c.textContent.trim();});
  }

  // `sized`: whether the element's width and height are part of its look, as
  // for a dot or a round button, rather than following from what's in it.
  function declarations(el, sized) {
    var s = getComputedStyle(el), out = [], display = ownDisplay(el);
    function add(name, value) {if (value !== null && value !== undefined && value !== '') out.push([name, value]);}
    if (/flex|grid/.test(display)) {
      add('display', display);
      if (s.flexDirection === 'column') add('flex-direction', 'column');
      if (s.flexWrap === 'wrap') add('flex-wrap', 'wrap');
      if (s.alignItems !== 'normal' && s.alignItems !== 'stretch') add('align-items', s.alignItems);
      if (s.justifyContent !== 'normal' && s.justifyContent !== 'flex-start') add('justify-content', s.justifyContent);
      var rowGap = parseFloat(s.rowGap) || 0, columnGap = parseFloat(s.columnGap) || 0;
      if (rowGap === columnGap) {
        if (rowGap) add('gap', px(rowGap));
      } else {
        if (rowGap) add('row-gap', px(rowGap));
        if (columnGap) add('column-gap', px(columnGap));
      }
      if (display.indexOf('grid') >= 0 && s.gridTemplateColumns !== 'none') {
        add('grid-template-columns', tracks(s.gridTemplateColumns));
      }
    } else if (display === 'inline-block') add('display', 'inline-block');
    if (sized) {
      add('width', px(parseFloat(s.width)));
      add('height', px(parseFloat(s.height)));
    }
    if (s.maxWidth !== 'none') add('max-width', s.maxWidth);
    if (s.aspectRatio !== 'auto') add('aspect-ratio', s.aspectRatio);
    if (parseFloat(s.minWidth)) add('min-width', px(parseFloat(s.minWidth)));
    if (parseFloat(s.minHeight)) add('min-height', px(parseFloat(s.minHeight)));
    if (lengths(s, 'padding') !== '0px') add('padding', lengths(s, 'padding'));
    var sides = ['Top', 'Right', 'Bottom', 'Left'].map(function (side) {return borderSide(s, side);});
    if (sides.every(function (b) {return b === sides[0];})) {
      if (sides[0] !== 'none') add('border', sides[0]);
    } else {
      ['top', 'right', 'bottom', 'left'].forEach(function (side, i) {
        if (sides[i] !== 'none') add('border-' + side, sides[i]);
      });
    }
    if (parseFloat(s.borderTopLeftRadius)) {
      add('border-radius', s.borderTopLeftRadius === '50%' || parseFloat(s.borderTopLeftRadius) > 999
        ? '50%' : px(parseFloat(s.borderTopLeftRadius)));
    }
    add('background-color', colorValue(s.backgroundColor));
    if (s.boxShadow !== 'none') add('box-shadow', s.boxShadow);
    if (!hasText(el)) return out;
    add('color', colorValue(s.color));
    add('font-family', s.fontFamily);
    add('font-size', px(parseFloat(s.fontSize)));
    if (parseInt(s.fontWeight, 10) !== 400) add('font-weight', s.fontWeight);
    if (s.fontStyle === 'italic') add('font-style', 'italic');
    if (s.lineHeight !== 'normal') add('line-height', guide.ratioOf(s.lineHeight, s.fontSize));
    if (s.letterSpacing !== 'normal' && parseFloat(s.letterSpacing)) add('letter-spacing', s.letterSpacing);
    if (s.textTransform !== 'none') add('text-transform', s.textTransform);
    if (el.tagName === 'A' || s.textDecorationLine !== 'none') {
      add('text-decoration', s.textDecorationLine === 'none' ? 'none' : s.textDecorationLine);
    }
    return out;
  }

  // What changes between two looks of one element, as declarations.
  var CHANGEABLE = ['background-color', 'color', 'border', 'border-top', 'border-right', 'border-bottom',
    'border-left', 'text-decoration', 'box-shadow'];
  function changes(plain, other) {
    var before = {};
    declarations(plain).forEach(function (d) {before[d[0]] = d[1];});
    return declarations(other).filter(function (d) {
      return CHANGEABLE.indexOf(d[0]) >= 0 && before[d[0]] !== d[1];
    });
  }
  function focusDeclarations(el) {
    var s = getComputedStyle(el);
    if (!parseFloat(s.outlineWidth) || s.outlineStyle === 'none') return [];
    return [['outline', px(parseFloat(s.outlineWidth)) + ' ' + s.outlineStyle + ' ' + colorValue(s.outlineColor)],
      ['outline-offset', px(parseFloat(s.outlineOffset))]];
  }

  function rule(selector, decls, indent) {
    indent = indent || '';
    return indent + selector + ' {\n' + decls.map(function (d) {
      return indent + '  ' + d[0] + ': ' + d[1] + ';';
    }).join('\n') + '\n' + indent + '}';
  }

  // The CSS for a sample, and its parts, each with its hover, pressed and
  // focus looks where the page has copies of them (the element of the same
  // id with "-hover" or "-focus" after it).
  function cssOf(id, selector, parts, sized) {
    var el = document.getElementById(id);
    if (!el) return '/* ' + id + ' is missing from this page */';
    var out = [];
    [[selector, id]].concat(parts.map(function (part) {return [selector + ' ' + part[0], part[1]];}))
      .forEach(function (entry) {
        var at = document.getElementById(entry[1]);
        if (!at) return;
        var own = declarations(at, sized.indexOf(entry[1]) >= 0);
        if (own.length) out.push(rule(entry[0], own));
        var hovered = document.getElementById(entry[1] + '-hover');
        var changed = hovered ? changes(at, hovered) : [];
        if (changed.length) {
          out.push('@media (hover: hover) {\n' + rule(entry[0] + ':hover', changed, '  ') + '\n}');
          out.push(rule(entry[0] + ':active', changed));
        }
        var focused = document.getElementById(entry[1] + '-focus');
        var ring = focused ? focusDeclarations(focused) : [];
        if (ring.length) out.push(rule(entry[0] + ':focus-visible', ring));
      });
    return out.join('\n\n');
  }

  // ------------------------------------------------- CSS: the site's rules

  // The other way to give a sample's CSS: the site's own rules for exactly
  // the classes its HTML has, read from the stylesheet as the browser holds
  // it. Unlike what is computed at one screen's width, these keep their
  // media queries, their hover and their nesting, so a layout that changes on
  // phones is given whole. A rule is taken when every class and id its
  // selector names is in the HTML; a rule for bare elements (p, h4) is left
  // to the other site's own styles. Variables are replaced by their values.

  // The selectors of a list, split at its top-level commas.
  function selectors(list) {
    var out = [], depth = 0, start = 0;
    for (var i = 0; i < list.length; i++) {
      var c = list.charAt(i);
      if (c === '(') depth++;
      else if (c === ')') depth--;
      else if (c === ',' && !depth) {out.push(list.slice(start, i).trim()); start = i + 1;}
    }
    out.push(list.slice(start).trim());
    return out;
  }

  // The classes and ids a selector requires of the HTML: those outside
  // :not(), whose classes it must not have. `&` (a nested rule's parent)
  // requires nothing more.
  function required(selector) {
    var bare = selector.replace(/:not\((?:[^()]|\([^()]*\))*\)/g, '');
    var names = bare.match(/[.#](?:\\.|[\w-])+/g) || [];
    return names.map(function (name) {return name.charAt(0) + name.slice(1).replace(/\\(.)/g, '$1');});
  }

  function namesIn(root) {
    var names = {};
    [root].concat(Array.prototype.slice.call(root.querySelectorAll('*'))).forEach(function (el) {
      if (el.id) names['#' + el.id] = true;
      Array.prototype.forEach.call(el.classList || [], function (c) {names['.' + c] = true;});
    });
    return names;
  }

  function takes(selector, names) {
    if (selector.indexOf('dg-') >= 0) return false;
    var need = required(selector);
    return need.length > 0 && need.every(function (name) {return names[name];});
  }

  // Variables replaced by their values, a color by its hex and name.
  function resolveVariables(text) {
    var root = getComputedStyle(document.documentElement);
    var colors = guide.colors();
    for (var pass = 0; pass < 8 && text.indexOf('var(') >= 0; pass++) {
      text = text.replace(/var\(\s*(--[\w-]+)\s*(?:,\s*((?:[^()]|\([^()]*\))*))?\)/g, function (all, name, fallback) {
        var slug = /^--color-([\w-]+)$/.exec(name);
        if (slug && colors.value[slug[1]]) return colors.value[slug[1]] + ' /* ' + colors.name[slug[1]] + ' */';
        var value = root.getPropertyValue(name).trim();
        return value || (fallback !== undefined ? fallback.trim() : all);
      });
    }
    // Colors as the browser writes them, rgb(…), as hex and named.
    text = text.replace(/rgba?\([^()]*\)/g, function (color) {
      var hex = toHex(color);
      if (!hex) return color; // translucent: kept as it is
      var name = colors.byHex[hex];
      return hex + (name ? ' /* ' + name + ' */' : '');
    });
    // calc(0.45rem * 8), as Tailwind writes spacing, worked out.
    return text.replace(/calc\(\s*([\d.]+)(rem|px)\s*\*\s*([\d.]+)\s*\)/g, function (all, n, unit, k) {
      var value = parseFloat(n) * parseFloat(k) * (unit === 'rem' ? ROOT_PX : 1);
      return px(value);
    });
  }

  // Indented CSS from the browser's one-line serialization.
  function indentCss(text) {
    var out = '', depth = 0;
    text.replace(/\s*([{};])\s*/g, '$1').split(/([{};])/).forEach(function (token) {
      if (token === '{') {out += ' {\n'; depth++; out += new Array(depth + 1).join('  ');}
      else if (token === '}') {
        depth--;
        out = out.replace(/\s+$/, '') + '\n' + new Array(depth + 1).join('  ') + '}\n' + new Array(depth + 1).join('  ');
      } else if (token === ';') out += ';\n' + new Array(depth + 1).join('  ');
      else out += token;
    });
    return out.replace(/\n\s*\n/g, '\n').trim();
  }

  function rulesOf(root) {
    var names = namesIn(root), layers = [], byLayer = {};
    function layerIndex(name) {
      if (layers.indexOf(name) < 0) layers.push(name);
      return name;
    }
    function walk(rules, layer, wrappers) {
      Array.prototype.forEach.call(rules, function (rule) {
        if (rule instanceof CSSImportRule) {
          if (rule.styleSheet) walk(rule.styleSheet.cssRules, rule.layerName ? layerIndex(rule.layerName) : layer, wrappers);
        } else if (typeof CSSLayerStatementRule !== 'undefined' && rule instanceof CSSLayerStatementRule) {
          rule.nameList.forEach(layerIndex);
        } else if (typeof CSSLayerBlockRule !== 'undefined' && rule instanceof CSSLayerBlockRule) {
          walk(rule.cssRules, layerIndex(rule.name || layer || ''), wrappers);
        } else if (rule instanceof CSSStyleRule) {
          var keep = selectors(rule.selectorText).filter(function (sel) {return takes(sel, names);});
          if (!keep.length) return;
          var text = rule.cssText;
          text = keep.join(', ') + text.slice(rule.selectorText.length);
          wrappers.slice().reverse().forEach(function (wrapper) {text = wrapper + ' {' + text + '}';});
          (byLayer[layer || ''] = byLayer[layer || ''] || []).push(text);
        } else if (rule.cssRules && rule.conditionText !== undefined) {
          var at = rule instanceof CSSMediaRule ? '@media ' : rule instanceof CSSSupportsRule ? '@supports '
            : '@container ' + (rule.containerName ? rule.containerName + ' ' : '');
          walk(rule.cssRules, layer, wrappers.concat([at + rule.conditionText]));
        }
      });
    }
    Array.prototype.forEach.call(document.styleSheets, function (sheet) {
      if (sheet.href && sheet.href.indexOf('/design/guide.css') >= 0) return;
      try {walk(sheet.cssRules, '', []);} catch (e) {/* another site's sheet: not ours to read */}
    });
    // In the order the layers are declared, unlayered last, as the cascade
    // weighs them.
    var order = layers.concat(['']);
    return order.map(function (layer) {return byLayer[layer] || [];}).reduce(function (all, some) {
      return all.concat(some);
    }, []).map(function (text) {return indentCss(resolveVariables(text));}).join('\n\n');
  }

  // ---------------------------------------------------------------- panels

  function snippet(text, label) {
    var frag = document.createDocumentFragment();
    var pre = document.createElement('pre');
    pre.className = 'dg-snippet';
    var code = document.createElement('code');
    code.textContent = text;
    pre.appendChild(code);
    frag.appendChild(pre);
    var copy = guide.copyButton(text, 'Copy');
    copy.setAttribute('aria-label', label);
    frag.appendChild(copy);
    return frag;
  }

  function way(title, body) {
    var section = document.createElement('div');
    section.className = 'dg-build-way';
    var h = document.createElement('h4');
    h.textContent = title;
    section.appendChild(h);
    section.appendChild(body);
    return section;
  }

  // A text style's panel follows from its sample alone: its tag says which
  // block, and everything else is measured. Made as a page would write it,
  // after the specimen, and then built like any other.
  var specimenCount = 0;
  function specimenPanel(specimen) {
    var sample = specimen.querySelector('.dg-specimen-sample > *');
    if (!sample) return;
    // The element that holds the words: <p><small>…</small></p> is small text.
    while (sample.children.length === 1 && !hasText(sample)) sample = sample.firstElementChild;
    var outer = specimen.querySelector('.dg-specimen-sample > *');
    if (!sample.id) sample.id = 'dg-specimen-' + (++specimenCount);
    if (!outer.id) outer.id = sample.id + '-block';
    var level = /^H([1-6])$/.exec(outer.tagName);
    var label = specimen.dataset.label || 'this text';
    var panel = document.createElement('div');
    panel.className = 'dg-build';
    panel.dataset.sample = outer.id;
    panel.dataset.cssName = specimen.dataset.cssName || (outer.classList[0] ? '.' + outer.classList[0]
      : outer.tagName.toLowerCase());
    panel.dataset.what = 'the “' + label.replace(/ \(.*\)$/, '') + '” style';
    panel.dataset.block = level ? 'core/heading' : 'core/paragraph';
    var list = document.createElement('ol');
    var first = document.createElement('li');
    first.innerHTML = level
      ? 'Add a <span data-wp-block="Heading"></span> block and pick level <strong>H' + level[1] + '</strong>.'
      : 'Add a <span data-wp-block="Paragraph"></span> block.';
    list.appendChild(first);
    var wanted = ['font', 'size', 'appearance', 'text-color', 'line-height'];
    if (getComputedStyle(sample).textTransform !== 'none') wanted.push('letter-case');
    if (parseFloat(getComputedStyle(sample).letterSpacing)) wanted.push('letter-spacing');
    wanted.forEach(function (name) {
      var step = document.createElement('li');
      step.dataset.wp = name;
      step.dataset.of = sample.id;
      list.appendChild(step);
    });
    var margin = document.createElement('li');
    margin.dataset.wp = 'margin-bottom';
    margin.dataset.of = outer.id;
    list.appendChild(margin);
    var mobile = specimen.dataset.sizeMobile && guide.varPx(specimen.dataset.sizeMobile);
    if (mobile && Math.abs(mobile - guide.varPx(specimen.dataset.size)) >= 0.5) {
      var phones = document.createElement('li');
      phones.textContent = 'On phones the site shrinks it to ' + px(mobile) + '. A WordPress size can’t change ' +
        'with the screen, so on a WordPress page it stays at the larger size.';
      list.appendChild(phones);
    }
    panel.appendChild(list);
    specimen.after(panel);
  }

  function buildPanel(panel, settings) {
    var heading = panel.closest('section') && panel.closest('section').querySelector('h2, h3');
    var subject = panel.dataset.what || (heading ? heading.textContent.trim() : 'this');
    var details = document.createElement('details');
    details.className = 'dg-build-details';
    var summary = document.createElement('summary');
    var ids = (panel.dataset.sample || '').split(' ').filter(Boolean);
    var showHtml = ids.length && panel.dataset.html !== 'none', showCss = ids.length && panel.dataset.css !== 'none';
    var ways = ['WordPress'].concat(showHtml ? ['HTML'] : [], showCss ? ['CSS'] : []);
    summary.textContent = panel.dataset.summary ||
      (panel.dataset.what ? 'Build ' + panel.dataset.what : 'Build it') + ' in ' +
      (ways.length > 1 ? ways.slice(0, -1).join(', ') + ' or ' + ways[ways.length - 1] : ways[0]);
    details.appendChild(summary);

    // WordPress: the page's own steps, moved in.
    var steps = document.createDocumentFragment();
    if (!settings) {
      var note = document.createElement('p');
      note.className = 'dg-note';
      note.textContent = 'WordPress’s settings couldn’t be read just now, so colors are given as custom colors ' +
        'and sizes in pixels. Its palette may have them.';
      steps.appendChild(note);
    }
    while (panel.firstChild) steps.appendChild(panel.firstChild);
    if (steps.querySelector('[data-typed]')) {
      var typed = document.createElement('p');
      typed.className = 'dg-note';
      typed.textContent = TYPED;
      steps.appendChild(typed);
    }
    details.appendChild(way('In WordPress', steps));

    if (showHtml) {
      var html = document.createDocumentFragment();
      var p = document.createElement('p');
      p.textContent = panel.dataset.component
        ? 'On SciStarter’s pages, ' + panel.dataset.component + ' draws this, so use that rather than copying ' +
          'the markup. It draws:'
        : 'SciStarter’s pages already load the site’s stylesheet, so this markup is all it takes:';
      html.appendChild(p);
      html.appendChild(snippet(htmlOf(ids), 'Copy the HTML for ' + subject));
      details.appendChild(way('In HTML, on SciStarter’s pages', html));
    }
    if (showCss) {
      var css = document.createDocumentFragment();
      var q = document.createElement('p');
      var rules = panel.dataset.css === 'rules';
      q.textContent = (rules
        ? 'On a site without SciStarter’s stylesheet, add these rules to the HTML above. They are the site’s own ' +
          'rules for its classes, so the look is the same at every screen size.'
        : 'On a site without SciStarter’s stylesheet, add these rules too. Rename the class if you like.') +
        (panel.dataset.cssNote ? ' ' + panel.dataset.cssNote : '');
      css.appendChild(q);
      var parts = (panel.dataset.cssParts || '').split(';').filter(Boolean).map(function (pair) {
        var at = pair.lastIndexOf('=');
        return [pair.slice(0, at).trim(), pair.slice(at + 1).trim()];
      });
      var sized = (panel.dataset.cssSize || '').split(' ').filter(Boolean);
      var cssText = rules ? rulesOf(cleaned(document.getElementById(ids[0])))
        : cssOf(ids[0], panel.dataset.cssName || '.sample', parts, sized);
      css.appendChild(snippet(cssText, 'Copy the CSS for ' + subject));
      details.appendChild(way('In CSS, on any other site', css));
    }
    panel.appendChild(details);
  }

  // ---------------------------------------------------------------- report

  // The site's text styles, as hidden probes measure them, against the
  // WordPress size an editor would pick for each.
  var TEXT_STYLES = [
    ['Display (hero headline)', '--text-4xl'], ['Heading 1', '--text-3xl'], ['Heading 2', '--text-2xl'],
    ['Heading 3', '--text-xl'], ['Heading 4', '--text-base'], ['Body text', '--text-base'],
    ['Small text', '--text-sm'], ['Fine print', '--text-xs']
  ];

  // Samples of the site's defaults, made where the site's styles reach them.
  function siteProbe(html) {
    var holder = guide.probes();
    var wrap = document.createElement('div');
    wrap.innerHTML = html;
    var el = wrap.firstElementChild;
    holder.appendChild(el);
    return el;
  }

  function reportTable(caption, head, rows) {
    var wrap = document.createElement('div');
    wrap.className = 'dg-scroll';
    var table = document.createElement('table');
    table.className = 'dg-table dg-wp-report';
    var cap = document.createElement('caption');
    cap.textContent = caption;
    table.appendChild(cap);
    var tr = table.createTHead().insertRow();
    head.forEach(function (h) {
      var th = document.createElement('th');
      th.scope = 'col';
      th.textContent = h;
      tr.appendChild(th);
    });
    var body = table.createTBody();
    rows.forEach(function (cells) {
      var row = body.insertRow();
      row.dataset.same = cells.same ? 'yes' : 'no';
      cells.forEach(function (cell, i) {
        var td = i ? row.insertCell() : document.createElement('th');
        if (!i) {td.scope = 'row'; row.appendChild(td);}
        putParts(td, cell);
      });
      var verdict = row.insertCell();
      verdict.className = 'dg-wp-verdict';
      verdict.textContent = cells.same ? '✓ Same' : '✗ Differs';
    });
    wrap.appendChild(table);
    return wrap;
  }

  function hexCell(hex) {
    if (!hex) return '—';
    var name = guide.colors().byHex[hex];
    return name ? [name + ' ', copyable(hex)] : [copyable(hex)];
  }

  function report(holder, settings) {
    holder.replaceChildren();
    if (!settings) {
      var p = document.createElement('p');
      p.className = 'dg-note';
      p.textContent = 'WordPress’s settings couldn’t be read just now, so there is nothing to compare.';
      holder.appendChild(p);
      return;
    }
    var colors = guide.colors();

    // Colors: every current site color, and whether the palette has it.
    var colorRows = Object.keys(colors.value).filter(function (slug) {return !colors.retired[slug];})
      .map(function (slug) {
        var hex = colors.value[slug], match = settings.byHex[hex], namesake = settings.bySlug[slug];
        var row = [[colors.name[slug]], [copyable(hex)],
          match ? [match.name] : namesake ? [namesake.name + ' is ', copyable(namesake.hex)] : ['not in the palette']];
        row.same = !!match;
        return row;
      });
    holder.appendChild(reportTable('The site’s colors, and WordPress’s palette',
      ['Site color', 'Site', 'In WordPress’s palette', 'Match'], colorRows));

    // Text sizes: WordPress offers only its own.
    var sizeRows = TEXT_STYLES.map(function (style) {
      var sitePx = guide.varPx(style[1]);
      var size = nearestSize(settings, sitePx);
      var row = [[style[0]], [copyable(px(sitePx))], size ? [size.name + ' (' + px(size.px) + ')'] : ['—']];
      row.same = !!size && Math.abs(size.px - sitePx) < 0.5;
      return row;
    });
    holder.appendChild(reportTable('The site’s text sizes, and WordPress’s nearest',
      ['Text style', 'Site', 'Nearest in WordPress', 'Match'], sizeRows));

    // The theme's own defaults, which an editor gets without setting
    // anything, against the site's.
    var styles = settings.wp.styles || {};
    var elements = styles.elements || {}, blocks = styles.blocks || {};
    var body = siteProbe('<p>Body</p>'), bodyStyle = getComputedStyle(body);
    var button = siteProbe('<a class="btn btn-primary" href="#">Button</a>'), buttonStyle = getComputedStyle(button);
    var buttonHover = siteProbe('<a class="btn btn-primary dg-hover" href="#">Button</a>');
    var rows = [];
    function compare(label, site, wpValue, kind) {
      var resolved = settings.resolve(wpValue);
      var row;
      if (kind === 'color') {
        var siteHex = toHex(site), wpHex = resolved && resolved.hex;
        row = [[label], hexCell(siteHex), wpHex ? hexCell(wpHex) : ['not set']];
        row.same = !!wpHex && wpHex === siteHex;
      } else if (kind === 'px') {
        var sitePx = parseFloat(site), wpPx = resolved ? resolved.px : NaN;
        row = [[label], [copyable(px(sitePx))],
          isNaN(wpPx) ? ['not set'] : [(resolved.size ? resolved.size.name + ' ' : '') + px(wpPx)]];
        row.same = !isNaN(wpPx) && Math.abs(wpPx - sitePx) < 0.5;
      } else {
        row = [[label], [String(site)], resolved ? [resolved.raw || String(wpValue)] : ['not set']];
        row.same = !!resolved && String(resolved.raw || wpValue).trim() === String(site).trim();
      }
      rows.push(row);
    }
    var typography = styles.typography || {};
    compare('Body text size', guide.varPx('--text-base'), typography.fontSize, 'px');
    compare('Body line height', guide.ratioOf(bodyStyle.lineHeight, bodyStyle.fontSize), typography.lineHeight, 'ratio');
    compare('Paragraph color', bodyStyle.color,
      ((blocks['core/paragraph'] || {}).color || {}).text || ((styles.color || {}).text), 'color');
    // Sizes from the type scale, as the site sets them on a computer screen,
    // whatever screen this report is read on.
    [['h1', '--text-3xl'], ['h2', '--text-2xl'], ['h3', '--text-xl'], ['h4', '--text-base']].forEach(function (h) {
      compare(h[0].toUpperCase() + ' size', guide.varPx(h[1]), (((elements[h[0]] || {}).typography) || {}).fontSize, 'px');
    });
    var heading = getComputedStyle(siteProbe('<h2>Heading</h2>'));
    compare('Heading color', heading.color,
      ((blocks['core/heading'] || {}).color || {}).text || (((elements.heading || {}).color) || {}).text, 'color');
    var wpButton = elements.button || {}, wpButtonBlock = blocks['core/button'] || {};
    compare('Button background', buttonStyle.backgroundColor,
      (wpButtonBlock.color || {}).background || (wpButton.color || {}).background, 'color');
    compare('Button hover background', getComputedStyle(buttonHover).backgroundColor,
      ((wpButton[':hover'] || {}).color || {}).background, 'color');
    compare('Button corner radius', buttonStyle.borderTopLeftRadius,
      ((wpButtonBlock.border || {}).radius) || ((wpButton.border || {}).radius), 'px');
    var padding = (wpButtonBlock.spacing || {}).padding || {};
    compare('Button padding, top and bottom', buttonStyle.paddingTop, padding.top, 'px');
    compare('Button padding, left and right', buttonStyle.paddingLeft, padding.left, 'px');
    compare('Button text size', buttonStyle.fontSize,
      (wpButtonBlock.typography || {}).fontSize || ((wpButton.typography || {}).fontSize), 'px');
    var layout = settings.wp.layout || {};
    var reading = parseFloat(getComputedStyle(document.getElementById('probe-reading') || siteProbe(
      '<div class="ss-small-container"></div>')).maxWidth);
    compare('Reading width (WordPress’s content width)', reading, layout.contentSize, 'px');
    compare('Wide width', guide.wideWidth, layout.wideSize, 'px');
    compare('Page edge, on tablets and larger', guide.ruleValue('.ss-container', 'padding-left', 'last'),
      ((styles.spacing || {}).padding || {}).left, 'px');
    holder.appendChild(reportTable('What a WordPress block looks like before an editor changes anything',
      ['Setting', 'Site', 'WordPress', 'Match'], rows));

    var differs = holder.querySelectorAll('tr[data-same="no"]').length;
    var summary = document.createElement('p');
    summary.textContent = differs
      ? differs + ' settings differ. For each, an editor has to set the site’s value by hand, on every block ' +
        'it affects, and this guide’s build steps say where.'
      : 'WordPress’s theme matches the site everywhere this report looks.';
    holder.insertBefore(summary, holder.firstChild);
  }

  guide.build = function (wp) {
    var settings = wp ? readSettings(wp) : null;
    document.querySelectorAll('.dg-specimen').forEach(specimenPanel);
    fillWordPressValues(settings);
    document.querySelectorAll('.dg-build').forEach(function (panel) {buildPanel(panel, settings);});
    document.querySelectorAll('[data-wp-report]').forEach(function (holder) {report(holder, settings);});
  };
})();
