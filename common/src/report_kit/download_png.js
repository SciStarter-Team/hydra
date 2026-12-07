// Rasterizes the chart's SVG — which carries its own styles — to a PNG
// at twice its size, for pasting into email.
document.addEventListener("click", function (event) {
  const button = event.target.closest("[data-download-png]");
  if (!button) return;

  const svg = document.querySelector("#report-chart svg");
  if (!svg) return;

  const width = svg.viewBox.baseVal.width;
  const height = svg.viewBox.baseVal.height;
  const scale = 2;
  const source = new XMLSerializer().serializeToString(svg);
  const url = URL.createObjectURL(new Blob([source], { type: "image/svg+xml" }));
  const image = new Image();

  image.onload = function () {
    const canvas = document.createElement("canvas");
    canvas.width = width * scale;
    canvas.height = height * scale;
    canvas.getContext("2d").drawImage(image, 0, 0, canvas.width, canvas.height);
    URL.revokeObjectURL(url);

    canvas.toBlob(function (blob) {
      const link = document.createElement("a");
      link.href = URL.createObjectURL(blob);
      link.download = button.dataset.filename;
      link.click();
      setTimeout(function () { URL.revokeObjectURL(link.href); }, 1000);
    }, "image/png");
  };

  image.onerror = function () {
    URL.revokeObjectURL(url);
    console.error("report: the chart could not be rasterized");
  };

  image.src = url;
});
