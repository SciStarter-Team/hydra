// Maps of the area a project or an event covers, as the detail pages, the
// finders and the exchange pages draw them.
//
// - `scistarter_maps.load()` fetches MapLibre the first time a map is
//   wanted, unless the page loaded it already.
// - `scistarter_maps.area_map(container, geometry)` makes a map of an area,
//   a GeoJSON geometry, fitted; `scistarter_maps.show_area(map, geometry)`
//   shows another on it.
//
// A part of an area too small to see at the map's zoom, such as one city of
// several across a country, is marked with a dot as well, which zooms to it
// when clicked; the dots follow the zoom. Orrery's coverage maps
// (templates/components/coverage_map/script.stpl.html) mark them the same.
(function () {
  if (window.scistarter_maps) return;

  var STYLE = 'https://tiles.openfreemap.org/styles/liberty';
  var COLOUR = '#037F9B';

  // A part narrower and shorter than this many pixels is marked with a dot.
  var SMALL = 20;

  var loading = null;

  // MapLibre, from the page's own copy when it has one, else fetched now.
  function load() {
    if (typeof maplibregl !== 'undefined') return Promise.resolve();
    if (loading) return loading;

    loading = new Promise(function (resolve, reject) {
      var css = document.createElement('link');
      css.rel = 'stylesheet';
      css.href = '/-static/maplibre-gl.css';
      document.head.appendChild(css);

      var script = document.createElement('script');
      script.src = '/-static/maplibre-gl.js';
      script.onload = function () { resolve(); };
      script.onerror = function () {
        loading = null;
        script.remove();
        reject(new Error('MapLibre failed to load'));
      };
      document.head.appendChild(script);
    });
    return loading;
  }

  // The corners of `coordinates`, GeoJSON coordinates nested however deep,
  // or null when there are none.
  function bounds_of(coordinates) {
    var bounds = new maplibregl.LngLatBounds();
    var any = false;
    (function extend(c) {
      if (typeof c[0] === 'number') { bounds.extend(c); any = true; } else { c.forEach(extend); }
    })(coordinates || []);
    return any ? bounds : null;
  }

  // The corners of each polygon of `geojson`, by its outer ring.
  function part_bounds(geojson) {
    switch (geojson && geojson.type) {
      case 'FeatureCollection': return geojson.features.flatMap(part_bounds);
      case 'Feature': return part_bounds(geojson.geometry);
      case 'GeometryCollection': return geojson.geometries.flatMap(part_bounds);
      case 'Polygon': return [bounds_of(geojson.coordinates[0])].filter(Boolean);
      case 'MultiPolygon':
        return geojson.coordinates.map(function (polygon) { return bounds_of(polygon[0]); }).filter(Boolean);
      default: return [];
    }
  }

  // Shows `bounds` on `map`: all of it, but no closer than a town's streets,
  // however small.
  function fit(map, bounds, options) {
    map.fitBounds(bounds, Object.assign({ padding: 30, maxZoom: 12 }, options));
  }

  // A dot at the centre of each part of the area `map` shows that's too
  // small to see at its zoom.
  function mark_small(map) {
    var dots = (map.area_parts || []).map(function (bounds, part) {
      var ne = map.project(bounds.getNorthEast());
      var sw = map.project(bounds.getSouthWest());
      if (Math.abs(ne.x - sw.x) >= SMALL || Math.abs(ne.y - sw.y) >= SMALL) return null;
      var centre = bounds.getCenter();
      return {
        type: 'Feature',
        geometry: { type: 'Point', coordinates: [centre.lng, centre.lat] },
        properties: { part: part }
      };
    }).filter(Boolean);
    map.getSource('area-dots').setData({ type: 'FeatureCollection', features: dots });
  }

  // The layers an area is drawn in, and the dots' behaviour, added to `map`
  // the first time it shows one.
  function add_layers(map, data) {
    map.addSource('area', { type: 'geojson', data: data });
    map.addLayer({ id: 'area-fill', type: 'fill', source: 'area', paint: { 'fill-color': COLOUR, 'fill-opacity': 0.25 } });
    map.addLayer({ id: 'area-line', type: 'line', source: 'area', paint: { 'line-color': COLOUR, 'line-width': 2 } });

    // MapLibre strokes a circle outside its radius, where Leaflet strokes
    // across it: 6 and 2 here is orrery's 7 and 2 across.
    map.addSource('area-dots', { type: 'geojson', data: { type: 'FeatureCollection', features: [] } });
    map.addLayer({
      id: 'area-dots',
      type: 'circle',
      source: 'area-dots',
      paint: {
        'circle-radius': 6,
        'circle-color': COLOUR,
        'circle-opacity': 0.9,
        'circle-stroke-color': COLOUR,
        'circle-stroke-width': 2
      }
    });
    map.on('zoomend', function () { mark_small(map); });
    map.on('click', 'area-dots', function (e) {
      var bounds = map.area_parts[e.features[0].properties.part];
      if (bounds) fit(map, bounds);
    });
    map.on('mouseenter', 'area-dots', function () { map.getCanvas().style.cursor = 'pointer'; });
    map.on('mouseleave', 'area-dots', function () { map.getCanvas().style.cursor = ''; });
  }

  // Shows `geometry` on `map`, in place of any area it showed, fitted.
  function show_area(map, geometry) {
    var data = { type: 'Feature', geometry: geometry, properties: {} };
    var source = map.getSource('area');
    if (source) {
      source.setData(data);
    } else {
      add_layers(map, data);
    }
    map.area_parts = part_bounds(geometry);
    var bounds = bounds_of(geometry.coordinates);
    if (bounds) fit(map, bounds, { duration: 0 });
    // A fit to the zoom the map was already at ends no zoom.
    mark_small(map);
  }

  // A map in `container` of `geometry`. MapLibre must be loaded.
  function area_map(container, geometry) {
    var map = new maplibregl.Map({ container: container, style: STYLE, center: [-98.5, 39.8], zoom: 3 });
    map.on('load', function () { show_area(map, geometry); });
    return map;
  }

  window.scistarter_maps = { load: load, area_map: area_map, show_area: show_area };
})();
