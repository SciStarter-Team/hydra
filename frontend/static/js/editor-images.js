/* The editors' image library (/-editor/images): pictures dropped anywhere on
 * the upload box, or pasted on the page, are uploaded as if chosen with its
 * file input, which works alone without this. */
(function () {
  "use strict";

  function upload(files) {
    var input = document.getElementById("editor-files");
    if (!input || !files || files.length === 0) return;
    var chosen = new DataTransfer();
    Array.prototype.forEach.call(files, function (file) {
      if (file.type.indexOf("image/") === 0) chosen.items.add(file);
    });
    if (chosen.files.length === 0) return;
    input.files = chosen.files;
    input.form.requestSubmit();
  }

  document.addEventListener("dragover", function (event) {
    if (event.target.closest && event.target.closest("#editor-upload")) {
      event.preventDefault();
    }
  });

  document.addEventListener("drop", function (event) {
    if (event.target.closest && event.target.closest("#editor-upload")) {
      event.preventDefault();
      upload(event.dataTransfer.files);
    }
  });

  document.addEventListener("paste", function (event) {
    if (!document.getElementById("editor-upload")) return;
    // Text pasted into a name or description is text.
    if (event.target.closest && event.target.closest("input, textarea")) return;
    upload(event.clipboardData && event.clipboardData.files);
  });
})();
