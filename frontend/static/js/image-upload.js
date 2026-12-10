/* A picture chosen for an image field (templates/site/image_field.stpl.html)
   is shrunk before it's uploaded when it's a JPEG or PNG over 1.5 MB, as
   most phone photos are: turned upright by its EXIF orientation, laid on
   white (a transparent PNG's background), and saved as a JPEG with its
   longest side 2400, 1800 or 1200 pixels, the largest that comes to 1.5 MB
   or less. The page shows pictures as they're uploaded, so this is what
   keeps a phone photo from weighing down every visit to it. One that can't
   be shrunk under it, or that the browser can't shrink, isn't sent, and the
   form says so, as orrery's does (`IMAGE_TOO_LARGE`, detail/form.js there).
   A picture of another kind goes up as it is, for the server to take or
   refuse.

   While it's on its way the status says so; an upload that fails, says
   that. What the server answers is its own (`add_upload_image`,
   src/add.rs). */
(function () {
  "use strict";

  var LIMIT = 1.5 * 1024 * 1024;
  var SIDES = [2400, 1800, 1200];
  var QUALITY = 0.85;
  var SHRINKABLE = ["image/jpeg", "image/png"];
  var TOO_LARGE = "This picture is too large to upload. Try a JPEG or PNG of 1.5 MB or less.";

  function status(text, failed) {
    var line = document.getElementById("add-image-status");
    if (!line) return;
    line.textContent = "";
    if (!text) return;
    var words = document.createElement("span");
    if (failed) words.className = "text-alert";
    words.textContent = text;
    line.appendChild(words);
  }

  // The inputs whose change is the shrunk picture's, to let through.
  var shrunk = new WeakSet();

  function encode(bitmap, side) {
    var scale = Math.min(1, side / Math.max(bitmap.width, bitmap.height));
    var canvas = document.createElement("canvas");
    canvas.width = Math.round(bitmap.width * scale);
    canvas.height = Math.round(bitmap.height * scale);
    var context = canvas.getContext("2d");
    context.fillStyle = "#fff";
    context.fillRect(0, 0, canvas.width, canvas.height);
    context.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
    return new Promise(function (resolve) {
      canvas.toBlob(resolve, "image/jpeg", QUALITY);
    });
  }

  // The largest of the sizes that fits, or nothing when none does.
  function shrink(file) {
    return createImageBitmap(file, { imageOrientation: "from-image" }).then(function (bitmap) {
      function attempt(i) {
        if (i === SIDES.length) {
          bitmap.close();
          return null;
        }
        return encode(bitmap, SIDES[i]).then(function (blob) {
          if (blob && blob.size <= LIMIT) {
            bitmap.close();
            return blob;
          }
          return attempt(i + 1);
        });
      }
      return attempt(0);
    });
  }

  function jpegName(name) {
    var dot = name.lastIndexOf(".");
    return (dot > 0 ? name.slice(0, dot) : name) + ".jpg";
  }

  // The upload control's own change, caught on its way down, before htmx
  // sends the file, and sent again with the shrunk picture in its place.
  document.addEventListener("change", function (e) {
    var input = e.target;
    if (!input.matches || !input.matches("input[type=file][data-image-upload]")) return;
    if (shrunk.has(input)) {
      shrunk.delete(input);
      return;
    }
    var file = input.files && input.files[0];
    if (!file || file.size <= LIMIT || SHRINKABLE.indexOf(file.type) < 0) return;

    e.stopPropagation();
    function refuse() {
      input.value = "";
      status(TOO_LARGE, true);
    }
    if (typeof createImageBitmap !== "function" || typeof DataTransfer !== "function") {
      refuse();
      return;
    }
    status("Uploading…", false);
    function send(blob) {
      if (!blob) {
        refuse();
        return;
      }
      var files = new DataTransfer();
      files.items.add(new File([blob], jpegName(file.name), { type: "image/jpeg", lastModified: file.lastModified }));
      input.files = files.files;
      shrunk.add(input);
      input.dispatchEvent(new Event("change", { bubbles: true }));
    }
    shrink(file).then(send, refuse);
  }, true);

  function isUpload(e) {
    return !!(e.target && e.target.matches && e.target.matches("input[type=file][data-image-upload]"));
  }
  document.addEventListener("htmx:before:request", function (e) {
    if (isUpload(e)) status("Uploading…", false);
  });
  function failed(e) {
    if (isUpload(e)) status("Upload failed", true);
  }
  document.addEventListener("htmx:error", failed);
  document.addEventListener("htmx:response:error", failed);
})();
