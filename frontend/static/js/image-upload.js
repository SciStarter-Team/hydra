/* A picture chosen for an image field (templates/site/image_field.stpl.html)
   is shrunk before it's uploaded when it's a JPEG or PNG over 1.5 MB, as
   most phone photos are: turned upright by its EXIF orientation, laid on
   white (a transparent PNG's background), and saved as a JPEG with its
   longest side 2400, 1800 or 1200 pixels, the largest that comes to 1.5 MB
   or less. The page shows pictures as they're uploaded, so this is what
   keeps a phone photo from weighing down every visit to it. One the browser
   can't shrink goes up as it is, for the server to take or refuse. */
(function () {
  "use strict";

  var LIMIT = 1.5 * 1024 * 1024;
  var SIDES = [2400, 1800, 1200];
  var QUALITY = 0.85;
  var SHRINKABLE = ["image/jpeg", "image/png"];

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

  // The largest of the sizes that fits, or failing that the smallest, if
  // it's smaller than the file itself; otherwise nothing.
  function shrink(file) {
    return createImageBitmap(file, { imageOrientation: "from-image" }).then(function (bitmap) {
      var tried = null;
      function attempt(i) {
        if (i === SIDES.length) {
          bitmap.close();
          return tried && tried.size < file.size ? tried : null;
        }
        return encode(bitmap, SIDES[i]).then(function (blob) {
          if (blob && blob.size <= LIMIT) {
            bitmap.close();
            return blob;
          }
          if (blob) tried = blob;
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
    if (typeof createImageBitmap !== "function" || typeof DataTransfer !== "function") return;

    e.stopPropagation();
    var status = document.getElementById("add-image-status");
    if (status) status.textContent = "Preparing the picture…";
    function send(blob) {
      if (blob) {
        var files = new DataTransfer();
        files.items.add(new File([blob], jpegName(file.name), { type: "image/jpeg", lastModified: file.lastModified }));
        input.files = files.files;
      }
      shrunk.add(input);
      input.dispatchEvent(new Event("change", { bubbles: true }));
    }
    shrink(file).then(send, function () { send(null); });
  }, true);
})();
