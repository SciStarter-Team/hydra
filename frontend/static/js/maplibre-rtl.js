// Right-to-left map labels. Without MapLibre's RTL text plugin, an Arabic or
// Hebrew name on the map's tiles is drawn left to right with its letters
// unjoined. Run once MapLibre is loaded, wherever it is (templates/site/
// head.stpl.html, area-map.js, the staff maps), which is MapLibre 5's own
// copy everywhere: plugin 0.3.0 is MapLibre 5's, and on 4.x it leaves a map
// with no labels at all. A page sets the plugin once: MapLibre throws on a
// second call, and its plugin status is no guard (orrery's 4.7.1 reads
// "requested" before any call). The plugin is fetched only when a map first
// has such a label to draw.
(function () {
  if (typeof maplibregl === 'undefined' || window.scistarter_rtl_text) return;
  window.scistarter_rtl_text = true;
  var set = maplibregl.setRTLTextPlugin('/-static/mirror/unpkg.com/@mapbox/mapbox-gl-rtl-text@0.3.0/dist/mapbox-gl-rtl-text.js', true);
  // Unset, the labels are drawn as before.
  if (set && set.catch) set.catch(function (err) { console.error('RTL text plugin', err); });
})();
