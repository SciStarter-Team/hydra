/* The finder pages (src/search/projects.rs, src/search/events.rs), made
   easier with scripts, as orrery's templates/finder/finder.js. Without
   them, each is a form that searches when pressed, and links; everything
   here adds to that:

   - the location box's autocomplete (OpenCage's, with postal codes from
     /-zipcode), and "Use my current location", which asks the device;
   - the visitor's time zone, which the Event Finder's days are days in;
   - the note that changes wait for the button, and "Clear form";
   - the goal and task on each card, clamped to a few lines until "more";
   - after htmx swaps in a search's results, the results brought into view
     and their count read out;
   - the Event Finder's map of what it found.

   Each page's own region (#finder-page) is swapped whole, so what's set up
   on it is set up again on every swap (`enhance`); the listeners on the
   document serve every swap. Its dialogs are detail-dialogs.js's. */
(function () {
    'use strict';

    if (window.scistarter_finder) { return; }
    window.scistarter_finder = true;

    const UNNAMED = 'Your current location';

    /* The location box: the plain input the server wrote, turned hidden and
       fed by the autocomplete put in its place. A place picked brings its
       coordinates; one typed is looked up by the server, so typing clears
       them. */
    function enhance_location(box) {
        const key = box.getAttribute('data-geosearch-key');
        if (box.located || typeof opencage === 'undefined' || !key) { return; }
        box.located = true;

        const name = box.querySelector('[data-location-name]');
        const longitude = box.querySelector('[data-location-longitude]');
        const latitude = box.querySelector('[data-location-latitude]');
        const form = box.closest('form');

        function choose(text, lon, lat) {
            name.value = text;
            longitude.value = lon == null ? '' : lon;
            latitude.value = lat == null ? '' : lat;
            changed(form);
        }

        const holder = document.createElement('div');
        holder.className = 'finder__autocomplete';
        box.insertBefore(holder, name);
        name.type = 'hidden';

        /* What the visitor sees is the autocomplete's query; the hidden name
           follows it, except while it shows a place just picked or located,
           which already set the name and coordinates. */
        let settled = name.value;
        const autocomplete = opencage.algoliaAutocomplete({
            container: holder,
            placeholder: 'City, State, or Zip Code',
            /* Its input is labelled by its submit button. */
            translations: { submitButtonTitle: 'Location' },
            initialState: name.value ? { query: name.value } : undefined,
            onStateChange: function (params) {
                const query = params.state.query || '';
                if (query === settled) { return; }
                settled = null;
                choose(query.trim(), null, null);
                if (query.trim()) { at_place(box); }
            },
            plugins: [
                {
                    getSources: function (params) {
                        const q = (params.query || '').trim();
                        if (q.length < 3 || q.length > 10 || !/\d/.test(q) || !/^[a-zA-Z0-9 \-]+$/.test(q)) { return []; }
                        return [{
                            sourceId: 'zipcode',
                            getItems: function () {
                                return fetch('/-zipcode/' + encodeURIComponent(q))
                                    .then(function (r) { return r.json(); })
                                    .then(function (data) { return data.results || []; })
                                    .catch(function () { return []; });
                            },
                            templates: {
                                header: function (params) { return params.html`<div class="aa-SourceHeader">Postal Code</div>`; },
                                item: function (params) { return params.html`<div class="aa-ItemContent">${params.item.formatted}</div>`; },
                            },
                            onSelect: function (params) {
                                settled = params.item.formatted;
                                choose(params.item.formatted, params.item.longitude, params.item.latitude);
                                params.setQuery(params.item.formatted);
                            },
                        }];
                    },
                },
                opencage.OpenCageGeoSearchPlugin({ key: key }, {
                    onSelect: function (params) {
                        settled = params.item.formatted;
                        choose(params.item.formatted, params.item.geometry.lng, params.item.geometry.lat);
                    },
                }),
            ],
        });

        /* The form's own label leads to the input the autocomplete made,
           under the id it was given. */
        const input = holder.querySelector('.aa-Input');
        const label = form.querySelector('label[for="' + name.id + '"]');
        if (input && label) { label.htmlFor = input.id; }

        box.set_place = function (text, lon, lat) {
            settled = text;
            autocomplete.setQuery(text);
            choose(text === UNNAMED ? '' : text, lon, lat);
        };
    }

    /* Typing a place in the Event Finder's box means searching there. */
    function at_place(box) {
        const where = box.closest('[data-whereabouts]');
        const choice = where && where.querySelector('select[name="where"]');
        if (choice && choice.value !== 'place') {
            choice.value = 'place';
            show_place(where);
        }
    }

    /* The Event Finder's fields that go with where it's asked to look. */
    function show_place(where) {
        const choice = where.querySelector('select[name="where"]');
        where.classList.toggle('is-at-place', choice.value === 'place');
        where.classList.toggle('is-only-online', choice.value === 'online');
        where.classList.toggle('is-near-somewhere', choice.value === 'near' || choice.value === 'place');
    }

    /* "Change location": the form's own box, brought into view and focused.
       On a phone the autocomplete is a button that opens a search. */
    function change_location(page) {
        const where = page.querySelector('[data-whereabouts]');
        const choice = where.querySelector('select[name="where"]');
        if (choice.value !== 'place') {
            choice.value = 'place';
            show_place(where);
            changed(choice.form);
        }
        const box = where.querySelector('.aa-Input, .aa-DetachedSearchButton, [data-location-name]');
        where.scrollIntoView({ block: 'nearest' });
        box.focus({ preventScroll: true });
    }

    /* Picking a month means searching it, and searching a month means
       picking one. */
    function month_picked(select) {
        const radio = select.form.querySelector('input[name="when"][value="in-month"]');
        if (select.value && !radio.checked) { radio.checked = true; }
    }

    function require_month(form) {
        const select = form.querySelector('select[name="month"]');
        if (!select) { return; }
        select.required = form.querySelector('input[name="when"][value="in-month"]').checked;
    }

    /* The device's position, asked of the browser only when the visitor
       asks to be located. */
    function locate(form) {
        const box = form.querySelector('[data-location-box]');
        const message = form.querySelector('[data-location-message]');
        const say = function (text) { if (message) { message.textContent = text; } };

        if (!navigator.geolocation) {
            say('This browser can’t tell where you are. Type a place instead.');
            return Promise.reject(new Error('no geolocation'));
        }

        say('Finding your location…');
        return new Promise(function (resolve, reject) {
            navigator.geolocation.getCurrentPosition(function (position) {
                say('');
                const lon = position.coords.longitude;
                const lat = position.coords.latitude;
                if (box.set_place) {
                    box.set_place(UNNAMED, lon, lat);
                } else {
                    box.querySelector('[data-location-name]').value = '';
                    box.querySelector('[data-location-longitude]').value = lon;
                    box.querySelector('[data-location-latitude]').value = lat;
                    changed(form);
                }
                at_place(box);
                resolve();
            }, function (error) {
                say(error.code === error.PERMISSION_DENIED
                    ? 'Location access is turned off for this site. Type a place instead.'
                    : 'We couldn’t find your location. Type a place instead.');
                reject(error);
            }, { timeout: 15000, maximumAge: 600000 });
        });
    }

    /* The form differs from the search shown until it's pressed. */
    function changed(form) {
        const note = form && form.querySelector('[data-unapplied]');
        if (note) { note.hidden = false; }
    }

    /* Every field as the page opens with nothing chosen. */
    function clear(form) {
        form.querySelectorAll('input').forEach(function (input) {
            if (input.type === 'checkbox') {
                input.checked = input.hasAttribute('data-default-on');
            } else if (input.type === 'radio') {
                const first = form.querySelector('input[type="radio"][name="' + input.name + '"]');
                input.checked = input === first;
            } else if (input.type === 'text' || input.type === 'search') {
                input.value = '';
            }
        });
        form.querySelectorAll('select').forEach(function (select) { select.selectedIndex = 0; });
        form.querySelectorAll('[data-clearable]').forEach(function (input) { input.remove(); });

        const box = form.querySelector('[data-location-box]');
        if (box) {
            if (box.set_place) { box.set_place('', null, null); }
            box.querySelectorAll('input').forEach(function (input) { input.value = ''; });
        }
        const where = form.querySelector('[data-whereabouts]');
        if (where) { show_place(where); }
        require_month(form);
        changed(form);
    }

    /* A goal or task longer than a few lines, clamped, with "more". */
    function clamp(text) {
        if (text.clamped) { return; }
        text.clamped = true;
        text.classList.add('is-clamped');
        if (text.scrollHeight <= text.clientHeight + 1) {
            text.classList.remove('is-clamped');
            return;
        }
        const more = document.createElement('button');
        more.type = 'button';
        more.className = 'finder-card__more';
        more.textContent = 'more';
        more.setAttribute('aria-expanded', 'false');
        more.addEventListener('click', function () {
            const open = text.classList.toggle('is-clamped') === false;
            more.textContent = open ? 'less' : 'more';
            more.setAttribute('aria-expanded', String(open));
        });
        text.after(more);
    }

    /* The Event Finder's map: a dot for each event found that's at a place,
       each opening to its name, linked. */
    async function draw_map(container) {
        if (container.events_map) { return; }
        const payload = document.getElementById(container.getAttribute('data-events-map'));
        if (!payload || !window.scistarter_maps) { return; }
        container.events_map = true;

        try {
            await scistarter_maps.load();
        } catch (err) {
            container.events_map = false;
            console.error('event map assets failed to load', err);
            return;
        }

        const events = JSON.parse(payload.textContent);
        const map = new maplibregl.Map({
            container: container.querySelector('.finder__map-display'),
            style: 'https://tiles.openfreemap.org/styles/liberty',
            center: [-98.35, 39.5],
            zoom: 3,
        });
        map.addControl(new maplibregl.NavigationControl({ showCompass: false }));

        events.forEach(function (event) {
            const link = document.createElement('a');
            link.href = event.link;
            link.textContent = event.name;
            new maplibregl.Marker({ element: scistarter_maps.dot() })
                .setLngLat([event.longitude, event.latitude])
                .setPopup(new maplibregl.Popup({ offset: 10 }).setDOMContent(link))
                .addTo(map);
        });

        if (events.length) {
            const bounds = new maplibregl.LngLatBounds();
            events.forEach(function (event) { bounds.extend([event.longitude, event.latitude]); });
            map.fitBounds(bounds, { padding: 24, maxZoom: 12, duration: 0 });
        }
    }

    /* What's set up on a finder page, or a swapped-in one. */
    function enhance(page) {
        if (!page || page.enhanced) { return; }
        page.enhanced = true;

        const zone = page.querySelector('[data-time-zone]');
        if (zone) {
            try {
                zone.value = Intl.DateTimeFormat().resolvedOptions().timeZone || zone.value;
            } catch (e) { /* The server reads the days in UTC. */ }
        }

        const where = page.querySelector('[data-whereabouts]');
        if (where) {
            where.classList.add('is-enhanced');
            show_place(where);
        }

        const form = page.querySelector('[data-finder-form]');
        if (form) { require_month(form); }

        page.querySelectorAll('[data-location-box]').forEach(enhance_location);
        page.querySelectorAll('[data-clamp]').forEach(clamp);
        page.querySelectorAll('[data-events-map]').forEach(draw_map);

        /* Asked for what's near them (`near=me`): the device is asked, and
           the search made from there. */
        if (page.hasAttribute('data-near-me') && !page.near_asked) {
            page.near_asked = true;
            locate(form).then(function () { form.requestSubmit(); }, function () {});
        }
    }

    /* Ahead of htmx, which would follow the link. */
    document.addEventListener('click', function (event) {
        const link = event.target.closest('#finder-page [data-change-location]');
        if (!link || event.ctrlKey || event.metaKey || event.shiftKey) { return; }
        event.preventDefault();
        event.stopPropagation();
        change_location(link.closest('#finder-page'));
    }, true);

    document.addEventListener('click', function (event) {
        const button = event.target.closest('#finder-page [data-locate], #finder-page [data-clear]');
        if (!button) { return; }
        const form = button.closest('form');
        if (button.hasAttribute('data-locate')) {
            locate(form).catch(function () {});
        } else {
            clear(form);
        }
    });

    function form_edited(event) {
        const form = event.target.closest && event.target.closest('#finder-page [data-finder-form]');
        if (!form) { return; }
        if (event.target.name === 'where') { show_place(event.target.closest('[data-whereabouts]')); }
        if (event.target.name === 'month') { month_picked(event.target); }
        require_month(form);
        if (event.target.matches('[data-location-name]') && event.target.value.trim()) {
            at_place(event.target.closest('[data-location-box]'));
        }
        changed(form);
    }
    document.addEventListener('input', form_edited);
    document.addEventListener('change', form_edited);

    /* After a search is swapped in, which htmx processes as the page's new
       region: its results in view, and their count read out (the count is a
       status, and takes the focus). */
    document.addEventListener('htmx:after:process', function (event) {
        const page = event.target;
        if (!page || page.id !== 'finder-page' || page.enhanced) { return; }
        enhance(page);

        const results = document.getElementById('finder-results');
        const status = page.querySelector('[data-results-status]');
        if (results) {
            const top = results.getBoundingClientRect().top;
            if (top < 0 || top > window.innerHeight * 0.6) {
                results.scrollIntoView({ block: 'start' });
            }
        }
        if (status) { status.focus({ preventScroll: true }); }
    });

    /* Every script the page loads has run by DOMContentLoaded, the
       autocomplete's library and the map's among them. */
    function enhance_page() { enhance(document.getElementById('finder-page')); }
    if (document.readyState === 'complete') {
        enhance_page();
    } else {
        document.addEventListener('DOMContentLoaded', enhance_page);
    }
})();
