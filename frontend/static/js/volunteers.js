// The Volunteer Manager (src/project/participants.rs), as orrery's
// project/volunteers.js: says when the filters differ from those applied,
// checks everyone on the page at once, counts who's checked, and starts a
// message to them, or to everyone listed when no one is. A message sent
// brings "Last contacted" up to date out of band; closing the dialog then
// leaves a blank message for the next.

(function() {
    const filters = document.querySelector('[data-volunteer-filters]');
    const recipients = document.getElementById('volunteer-recipients');
    if(!filters || !recipients) return;

    function unapplied() {
        const applied = filters.dataset;
        return filters.elements.relation.value !== applied.appliedRelation
            || filters.elements.starred.value !== applied.appliedStarred
            || filters.elements.q.value.trim() !== applied.appliedQ;
    }

    function show_unapplied() {
        filters.querySelector('[data-unapplied]').hidden = !unapplied();
    }

    filters.addEventListener('input', show_unapplied);
    filters.addEventListener('change', show_unapplied);

    function boxes() {
        return Array.from(recipients.querySelectorAll('input[data-check]'));
    }

    function count_checked() {
        const all = boxes();
        const checked = all.filter(function(box) { return box.checked; }).length;
        recipients.querySelectorAll('[data-checked-count]').forEach(function(count) {
            count.textContent = String(checked);
        });
        const every = recipients.querySelector('[data-check-all]');
        if(every) {
            every.checked = all.length > 0 && checked === all.length;
            every.indeterminate = checked > 0 && checked < all.length;
        }
        return checked;
    }

    recipients.addEventListener('change', function(e) {
        if(e.target.matches('[data-check-all]')) {
            boxes().forEach(function(box) { box.checked = e.target.checked; });
        }
        if(e.target.matches('[data-check-all], [data-check]')) count_checked();
    });

    recipients.addEventListener('click', function(e) {
        if(!e.target.closest('[data-open-dialog="volunteer-message-dialog"]')) return;
        const audience = count_checked() > 0 ? 'checked' : 'matching';
        recipients.querySelector('input[name="audience"][value="' + audience + '"]').checked = true;
    });

    const dialog = recipients.querySelector('[data-message-dialog]');
    const blank = document.getElementById('volunteer-message');
    if(dialog && blank) {
        const unwritten = blank.outerHTML;
        dialog.addEventListener('close', function() {
            const message = document.getElementById('volunteer-message');
            if(!message || !message.querySelector('[role="status"]')) return;
            message.outerHTML = unwritten;
            htmx.process(document.getElementById('volunteer-message'));
        });
    }

    count_checked();
    show_unapplied();
})();
