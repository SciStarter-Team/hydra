/* The site's menus: the header's drop-downs, the phone menu that holds them,
   and the signed-in phone bar's "More". Each button names what it opens with
   aria-controls and says whether it's open with aria-expanded.

   Without scripts, mega-menu-accessible.css and logged-in-nav.css show the
   links instead. */
(function () {
    'use strict';

    const BUTTONS = '[data-menu-button], [data-site-menu-open], [data-nav-more]';

    function panel_of(button) {
        return document.getElementById(button.getAttribute('aria-controls'));
    }

    function is_open(button) {
        return button.getAttribute('aria-expanded') === 'true';
    }

    function set_open(button, open) {
        const panel = panel_of(button);
        if (!panel) { return; }
        button.setAttribute('aria-expanded', open ? 'true' : 'false');
        if (button.hasAttribute('data-menu-button')) {
            panel.classList.toggle('hidden', !open);
        } else if (button.hasAttribute('data-site-menu-open')) {
            panel.classList.toggle('off-canvas', !open);
        } else {
            panel.classList.toggle('open', open);
        }
    }

    function open_buttons(selector) {
        return Array.from(document.querySelectorAll(selector)).filter(is_open);
    }

    function close_site_menu() {
        open_buttons('[data-site-menu-open]').forEach(function (button) {
            set_open(button, false);
            button.focus();
        });
    }

    document.addEventListener('click', function (event) {
        if (event.target.closest('[data-site-menu-close]')) {
            close_site_menu();
            return;
        }

        const clicked = event.target.closest(BUTTONS);
        open_buttons('[data-menu-button], [data-nav-more]').forEach(function (button) {
            const panel = panel_of(button);
            if (button !== clicked && !(panel && panel.contains(event.target))) {
                set_open(button, false);
            }
        });
        if (!clicked) { return; }

        const open = !is_open(clicked);
        set_open(clicked, open);
        if (open && clicked.hasAttribute('data-site-menu-open')) {
            const close = panel_of(clicked).querySelector('[data-site-menu-close]');
            if (close) { close.focus(); }
        }
    });

    /* Escape closes the menu the focus is in: the innermost, if one is inside
       another. */
    document.addEventListener('keydown', function (event) {
        if (event.key !== 'Escape') { return; }
        const around = open_buttons(BUTTONS).filter(function (button) {
            const panel = panel_of(button);
            return button === document.activeElement || (panel && panel.contains(document.activeElement));
        });
        const innermost = around.find(function (button) {
            return !around.some(function (other) {
                return other !== button && panel_of(button).contains(other);
            });
        });
        if (!innermost) { return; }
        set_open(innermost, false);
        innermost.focus();
    });
})();
