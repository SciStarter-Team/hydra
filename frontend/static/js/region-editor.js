/* The area editor (templates/site/region_editor.stpl.html), as orrery's
   forms have it: a map the area is drawn on, with a polygon tool, a
   rectangle tool and a trash can (MapboxDraw's, but for the rectangle,
   which is this file's), and a search for civil regions by name
   (js/combobox.js), each of which, picked, joins what's drawn.

   What's drawn is sent in the hidden field as one MultiPolygon, or nothing,
   and the field is written only as the drawing changes: a form opened
   with an area isn't changed by being opened. A map can't be drawn while
   its editor is hidden (it would measure itself as nothing), so each is
   drawn when its editor first shows, and resized as it changes size.

   Loaded with Head::with_region_editor, after MapLibre and MapboxDraw. */
(function () {
  "use strict";
  if (typeof maplibregl === "undefined" || typeof MapboxDraw === "undefined") return;

  var STYLE = "https://tiles.openfreemap.org/styles/liberty";

  // Where a map with nothing drawn starts, as orrery's does, until the
  // visitor's whereabouts are known (`crate::add::regions::centre`).
  var START = { center: [-105.585522, 39.8333333], zoom: 3 };
  var CENTRE_PATH = "/add/region-centre";

  // MapboxDraw names the parts of the map it finds and makes as Mapbox GL
  // names them; MapLibre's are named the same way, with its own prefix.
  var classes = MapboxDraw.constants.classes;
  classes.CANVAS = "maplibregl-canvas";
  classes.CONTROL_BASE = "maplibregl-ctrl";
  classes.CONTROL_PREFIX = "maplibregl-ctrl-";
  classes.CONTROL_GROUP = "maplibregl-ctrl-group";
  classes.ATTRIBUTION = "maplibregl-ctrl-attrib";

  // A rectangle, drawn by two clicks at opposite corners, following the
  // pointer between them. Escape, or the trash can, gives it up.
  var Rectangle = {
    onSetup: function () {
      var rectangle = this.newFeature({
        type: "Feature",
        properties: {},
        geometry: { type: "Polygon", coordinates: [[]] },
      });
      this.addFeature(rectangle);
      this.clearSelectedFeatures();
      this.updateUIClasses({ mouse: "add" });
      this.setActionableState({ trash: true });
      return { rectangle: rectangle, corner: null };
    },
    onClick: function (state, e) {
      if (!state.corner) {
        state.corner = [e.lngLat.lng, e.lngLat.lat];
        return;
      }
      // A tap has no pointer to follow: the corner is where it lands.
      Rectangle.onMouseMove.call(this, state, e);
      this.changeMode("simple_select", { featureIds: [state.rectangle.id] });
    },
    onTap: function (state, e) {
      Rectangle.onClick.call(this, state, e);
    },
    onMouseMove: function (state, e) {
      if (!state.corner) return;
      var a = state.corner;
      var b = [e.lngLat.lng, e.lngLat.lat];
      state.rectangle.setCoordinates([[a, [b[0], a[1]], b, [a[0], b[1]]]]);
    },
    onKeyUp: function (state, e) {
      if (e.key === "Escape") this.changeMode("simple_select");
    },
    onTrash: function (state) {
      this.deleteFeature([state.rectangle.id], { silent: true });
      this.changeMode("simple_select");
    },
    onStop: function (state) {
      this.updateUIClasses({ mouse: "none" });
      if (this.getFeature(state.rectangle.id) === undefined) return;
      // A rectangle with no width or no height is none.
      var ring = state.rectangle.coordinates[0] || [];
      var a = ring[0];
      var b = ring[2];
      if (a && b && a[0] !== b[0] && a[1] !== b[1]) {
        this.fire("draw.create", { features: [state.rectangle.toGeoJSON()] });
      } else {
        this.deleteFeature([state.rectangle.id], { silent: true });
        this.changeMode("simple_select", {}, { silent: true });
      }
    },
    toDisplayFeatures: function (state, geojson, display) {
      var active = geojson.properties.id === state.rectangle.id;
      geojson.properties.active = active ? "true" : "false";
      if (!active || state.corner) display(geojson);
    },
  };

  // The polygons of a Polygon or a MultiPolygon, each as its rings.
  function polygons(geometry) {
    if (!geometry || !geometry.coordinates) return [];
    if (geometry.type === "Polygon") return [geometry.coordinates];
    if (geometry.type === "MultiPolygon") return geometry.coordinates;
    return [];
  }

  function features(geometry) {
    return polygons(geometry).map(function (rings) {
      return { type: "Feature", properties: {}, geometry: { type: "Polygon", coordinates: rings } };
    });
  }

  function hidden(editor) {
    return document.getElementById(editor.getAttribute("data-target"));
  }

  // The map in its place, at its size, with what the field holds drawn on
  // it.
  function draw(editor) {
    var display = editor.querySelector("[data-region-map]");
    var map = new maplibregl.Map({ container: display, style: STYLE, center: START.center, zoom: START.zoom });
    map.addControl(new maplibregl.NavigationControl({ showCompass: false }), "top-left");
    var drawing = new MapboxDraw({
      displayControlsDefault: false,
      controls: { polygon: true, trash: true },
      modes: Object.assign({ draw_rectangle: Rectangle }, MapboxDraw.modes),
    });
    map.addControl(drawing, "top-left");
    editor.regionMap = { map: map, drawing: drawing, ready: false };
    tools(editor);

    map.on("load", function () {
      editor.regionMap.ready = true;
      var value = hidden(editor).value;
      if (value) {
        try {
          drawing.add({ type: "FeatureCollection", features: features(JSON.parse(value)) });
        } catch (e) {}
      }
      zoom(editor);
      if (!value) startNearby(editor);
    });
    map.on("draw.create", function () { drawn(editor); });
    map.on("draw.update", function () { drawn(editor); });
    map.on("draw.delete", function () { drawn(editor); });
  }

  // The rectangle's button, after the polygon's, and every button named
  // for those who can't see its picture.
  function tools(editor) {
    var map = editor.regionMap.map;
    var drawing = editor.regionMap.drawing;
    var container = map.getContainer();
    var polygon = container.querySelector(".mapbox-gl-draw_polygon");
    var trash = container.querySelector(".mapbox-gl-draw_trash");
    if (!polygon || !trash) return;
    polygon.title = "Draw a polygon";
    polygon.setAttribute("aria-label", "Draw a polygon");
    trash.title = "Delete the shape clicked on";
    trash.setAttribute("aria-label", "Delete the shape clicked on");
    var rectangle = document.createElement("button");
    rectangle.type = "button";
    rectangle.className = "mapbox-gl-draw_ctrl-draw-btn region-editor-rectangle";
    rectangle.title = "Draw a rectangle";
    rectangle.setAttribute("aria-label", "Draw a rectangle");
    polygon.after(rectangle);
    rectangle.addEventListener("click", function () {
      drawing.changeMode(drawing.getMode() === "draw_rectangle" ? "simple_select" : "draw_rectangle");
      rectangle.classList.toggle("active", drawing.getMode() === "draw_rectangle");
    });
    map.on("draw.modechange", function (e) {
      rectangle.classList.toggle("active", e.mode === "draw_rectangle");
    });
  }

  // The field, from what's drawn, and the form told it's changed
  // (js/detail-form.js).
  function drawn(editor) {
    var coordinates = editor.regionMap.drawing.getAll().features
      .filter(function (feature) { return feature.geometry.type === "Polygon"; })
      .map(function (feature) { return feature.geometry.coordinates; });
    hidden(editor).value = coordinates.length ? JSON.stringify({ type: "MultiPolygon", coordinates: coordinates }) : "";
    editor.dispatchEvent(new CustomEvent("ss:changed", { bubbles: true }));
  }

  // The map around what's drawn: a point's surroundings, a shape whole, or,
  // with nothing drawn, where maps start.
  function zoom(editor) {
    var map = editor.regionMap.map;
    var bounds = new maplibregl.LngLatBounds();
    var any = false;
    editor.regionMap.drawing.getAll().features.forEach(function (feature) {
      polygons(feature.geometry).forEach(function (rings) {
        rings.forEach(function (ring) {
          ring.forEach(function (point) {
            bounds.extend(point);
            any = true;
          });
        });
      });
    });
    if (!any) {
      map.jumpTo(START);
    } else if (bounds.getWest() === bounds.getEast() || bounds.getSouth() === bounds.getNorth()) {
      map.jumpTo({ center: bounds.getCenter(), zoom: 5 });
    } else {
      map.fitBounds(bounds, { padding: 20, duration: 0 });
    }
  }

  // A map with nothing drawn moves to where the visitor is, if that's known.
  function startNearby(editor) {
    fetch(CENTRE_PATH, { credentials: "same-origin", headers: { Accept: "application/json" } })
      .then(function (r) { return r.ok ? r.json() : null; })
      .then(function (point) {
        if (point && !editor.regionMap.drawing.getAll().features.length) editor.regionMap.map.panTo(point);
      })
      .catch(function () {});
  }

  // A region found by name joins what's drawn.
  function picked(editor, option) {
    var geometry;
    try {
      geometry = JSON.parse(option.getAttribute("data-geometry"));
    } catch (e) {
      return;
    }
    if (!editor.regionMap) return;
    if (!editor.regionMap.ready) {
      editor.regionMap.map.once("load", function () { picked(editor, option); });
      return;
    }
    var name = option.textContent.trim();
    editor.regionMap.drawing.add({ type: "FeatureCollection", features: features(geometry) });
    drawn(editor);
    zoom(editor);
    editor.querySelector("[data-region-query]").value = name;
    var status = editor.querySelector("[data-region-status]");
    if (status) status.textContent = "Added " + name;
  }

  function init(editor) {
    if (editor.regionWatched) return;
    editor.regionWatched = true;
    var display = editor.querySelector("[data-region-map]");
    new ResizeObserver(function () {
      if (editor.regionMap) {
        editor.regionMap.map.resize();
      } else if (display.clientWidth && display.clientHeight) {
        draw(editor);
      }
    }).observe(display);
  }

  function initAll(root) {
    if (root.matches && root.matches("[data-region-editor]")) init(root);
    if (root.querySelectorAll) root.querySelectorAll("[data-region-editor]").forEach(init);
  }

  // The note under the search (`data-region-note`), where it can be seen,
  // and said aloud by the search's status line as well; nothing hides it.
  // The search's answer brings its own note.
  function note(editor, words) {
    var line = editor.querySelector("[data-region-note]");
    if (!line) return;
    line.textContent = words;
    line.hidden = !words;
    var status = editor.querySelector("[data-region-status]");
    if (words && status) status.textContent = words;
  }

  // The region editor a request is its search's, if it is.
  function searching(e) {
    var input = e.target;
    return input && input.matches && input.matches("[data-region-query]") ? input.closest("[data-region-editor]") : null;
  }

  // A search being made takes back what the last one noted.
  document.addEventListener("htmx:before:request", function (e) {
    var editor = searching(e);
    if (editor) note(editor, "");
  });

  // A search with no answer (the server failed, or the request never got
  // there) says the search isn't working, in the server's words
  // (`data-unreachable`); js/combobox.js keeps the failure out of the
  // options.
  function unanswered(e) {
    var editor = searching(e);
    var line = editor && editor.querySelector("[data-region-note]");
    if (line) note(editor, line.getAttribute("data-unreachable"));
  }
  document.addEventListener("htmx:response:error", unanswered);
  document.addEventListener("htmx:error", unanswered);

  document.addEventListener("ss:pick", function (e) {
    var editor = e.target.closest && e.target.closest("[data-region-editor]");
    if (editor) picked(editor, e.target);
  });

  initAll(document);
  // Swapped in later, as a refused submission's form is: htmx fires this
  // on each root of the new content once it's in the page.
  document.addEventListener("htmx:after:process", function (e) {
    if (e.target) initAll(e.target);
  });
})();
