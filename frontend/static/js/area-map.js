// Maps of the area a project or an event covers, as the detail pages, the
// finders and the exchange pages draw them, in orrery's look
// (templates/components/coverage_map/script.stpl.html there).
//
// - `scistarter_maps.load()` fetches MapLibre the first time a map is
//   wanted, unless the page loaded it already.
// - `scistarter_maps.base_map(container, options)` makes the map every
//   map here draws on, as orrery's `base_map`: its zoom buttons at the top
//   left, zooming out to the whole world and in to a building.
// - `scistarter_maps.area_map(container, geometry)` makes a map of an area,
//   a GeoJSON geometry, fitted; `scistarter_maps.show_area(map, geometry)`
//   shows another on it.
// - `scistarter_maps.fit(map, bounds, options)` shows `bounds` on a map,
//   no closer than a town's streets.
// - `scistarter_maps.dot()` makes the dot that marks a place on a map, as an
//   element for a MapLibre marker.
//
// A part of an area too small to see at the map's zoom, such as one city of
// several across a country, is marked with a dot as well, which zooms to it
// when clicked; the dots follow the zoom. Orrery's coverage maps
// (templates/components/coverage_map/script.stpl.html) mark them the same.
(function () {
  if (window.scistarter_maps) return;

  var STYLE = 'https://tiles.openfreemap.org/styles/liberty';

  // How an area is drawn, as orrery draws one (its `SHAPE`): an outline two
  // pixels wide, over a fill a fifth as strong.
  var SHAPE = { colour: '#47a8d4', width: 2, fill_opacity: 0.2 };

  // The dot marking a place, or a part of an area too small to see: Coral
  // Action ringed in white. Against the area's blue, the pair colour-blind
  // readers still tell apart, and darker than the map beneath, the ring
  // parting it from water, land and its neighbours. MapLibre strokes a
  // circle outside its radius, where Leaflet strokes across it: 5.75 and 2.5
  // here is orrery's 7 and 2.5, the same disc and ring.
  var DOT = { radius: 5.75, colour: '#D63511', ring: '#fff', ring_width: 2.5 };

  // A part narrower and shorter than this many pixels is marked with a dot.
  var SMALL = 20;

  // How far out and in a map zooms, and the closest a fit to what it shows
  // comes (a town's streets): orrery's Leaflet zooms 1, 20 and 12. Leaflet
  // draws MapLibre's tiles a zoom level up (leaflet-maplibre-gl), so these
  // show the same.
  var MIN_ZOOM = 0;
  var MAX_ZOOM = 19;
  var FIT_MAX_ZOOM = 11;

  var loading = null;

  // A script, run.
  function run(src) {
    return new Promise(function (resolve, reject) {
      var script = document.createElement('script');
      script.src = src;
      script.onload = function () { resolve(); };
      script.onerror = function () {
        script.remove();
        reject(new Error(src + ' failed to load'));
      };
      document.head.appendChild(script);
    });
  }

  // MapLibre, from the page's own copy when it has one (with its RTL labels,
  // as the page's head sets them), else fetched now, and its RTL labels set
  // (maplibre-rtl.js); a map without them still draws.
  function load() {
    if (typeof maplibregl !== 'undefined') return Promise.resolve();
    if (loading) return loading;

    loading = new Promise(function (resolve, reject) {
      var css = document.createElement('link');
      css.rel = 'stylesheet';
      css.href = '/-static/maplibre-gl.css';
      document.head.appendChild(css);

      run('/-static/maplibre-gl.js').then(function () {
        return run('/-static/js/maplibre-rtl.js').catch(console.error);
      }).then(resolve, function (err) {
        loading = null;
        reject(err);
      });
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
    map.fitBounds(bounds, Object.assign({ padding: 20, maxZoom: FIT_MAX_ZOOM }, options));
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
    map.addLayer({ id: 'area-fill', type: 'fill', source: 'area', paint: { 'fill-color': SHAPE.colour, 'fill-opacity': SHAPE.fill_opacity } });
    map.addLayer({ id: 'area-line', type: 'line', source: 'area', paint: { 'line-color': SHAPE.colour, 'line-width': SHAPE.width } });

    map.addSource('area-dots', { type: 'geojson', data: { type: 'FeatureCollection', features: [] } });
    map.addLayer({
      id: 'area-dots',
      type: 'circle',
      source: 'area-dots',
      paint: {
        'circle-radius': DOT.radius,
        'circle-color': DOT.colour,
        'circle-opacity': 1,
        'circle-stroke-color': DOT.ring,
        'circle-stroke-width': DOT.ring_width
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

  // The map every map here draws on, in `container`, with any MapLibre map
  // `options` of its own: the zoom buttons at the top left, as orrery's
  // Leaflet maps have theirs. MapLibre must be loaded.
  function base_map(container, options) {
    var map = new maplibregl.Map(Object.assign({
      container: container,
      style: STYLE,
      center: [-98.5, 39.8],
      zoom: 3,
      minZoom: MIN_ZOOM,
      maxZoom: MAX_ZOOM
    }, options));
    map.addControl(new maplibregl.NavigationControl({ showCompass: false }), 'top-left');
    return map;
  }

  // A map in `container` of `geometry`. MapLibre must be loaded.
  function area_map(container, geometry) {
    var map = base_map(container);
    map.on('load', function () { show_area(map, geometry); });
    return map;
  }

  // The dot, as an element for a MapLibre marker.
  function dot() {
    var element = document.createElement('span');
    var size = 2 * (DOT.radius + DOT.ring_width) + 'px';
    Object.assign(element.style, {
      display: 'block',
      boxSizing: 'border-box',
      width: size,
      height: size,
      border: DOT.ring_width + 'px solid ' + DOT.ring,
      borderRadius: '50%',
      background: DOT.colour,
      cursor: 'pointer'
    });
    return element;
  }

  window.scistarter_maps = {
    load: load,
    base_map: base_map,
    area_map: area_map,
    show_area: show_area,
    fit: fit,
    dot: dot
  };
})();
