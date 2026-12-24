/// The worker that keeps the pictures of the last moments ([[Shots]], `shots.blood`). It is handed
/// `{ shot: { frame, t_ms, width, height, pixels, quality, kept } }`, a picture's RGBA pixels moved over, which it
/// encodes as JPEG on a canvas in memory (`willReadFrequently`: drawn and read by the CPU, never the GPU) and keeps, the
/// newest `kept`; and `{ send: { url, token } }`, on which it posts what it keeps (then lets go of it: the ring starts
/// again) as the account `token` signs in, each one a JSON line (`frame`, `t_ms`: the page's clock, `bytes`) followed by
/// that many bytes of JPEG, and answers `{ status, answer }` (or `{ error }`). Messages are handled in turn.
let kept = [];
let turn = Promise.resolve();

self.onmessage = ({ data }) => {
  turn = turn
    .then(() => (data.send ? send(data.send) : keep(data.shot)))
    .catch((error) => self.postMessage({ error: String(error) }));
};

async function keep({ frame, t_ms, width, height, pixels, quality, kept: most }) {
  const canvas = new OffscreenCanvas(width, height);
  const context = canvas.getContext("2d", { willReadFrequently: true });
  context.putImageData(new ImageData(new Uint8ClampedArray(pixels), width, height), 0, 0);
  const blob = await canvas.convertToBlob({ type: "image/jpeg", quality });
  kept.push({ frame, t_ms, jpeg: new Uint8Array(await blob.arrayBuffer()) });
  while (kept.length > most) kept.shift();
}

async function send({ url, token }) {
  const shots = kept;
  kept = [];
  if (shots.length === 0) return;
  const text = new TextEncoder();
  const parts = shots.flatMap(({ frame, t_ms, jpeg }) => [
    text.encode(`${JSON.stringify({ frame, t_ms, bytes: jpeg.length })}\n`), jpeg,
  ]);
  const response = await fetch(url, {
    method: "POST",
    body: new Blob(parts),
    headers: { authorization: `Bearer ${token}`, "content-type": "application/octet-stream" },
  });
  self.postMessage({ status: response.status, answer: await response.text() });
}
