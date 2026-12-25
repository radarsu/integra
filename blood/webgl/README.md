# ig.webgl

`ig.gpu` in browsers without WebGPU: the same command streams, carried out over WebGL2. The renderer and its WGSL
stay as they are; `docs/architecture/rendering-tiers.md` says why the engine does not leave this to `wgpu`.

Two parts. `shader/` reads WGSL and writes GLSL ES 3.00 (`webgl.blood` has its interface). The driver, all that is
beside it here, makes WebGL2 do what a stream says.

## Using it

```js
import { openWebGpu } from "./gpu/web.js";
import { openWebGl } from "./webgl/web.js";

const canvases = { screen: document.querySelector("canvas") };
const gpu = (await openWebGpu({ canvases })) ?? (await openWebGl({ canvases }));
const { instance } = await WebAssembly.instantiateStreaming(fetch("game.wasm"), { env: { ...gpu.env } });
gpu.attach(instance.exports.memory);
```

`webgl/build.sh <directory>` puts `web.js` and the `webgl.wasm` it loads there. The game's module does not know
which of the two it got but for `gpu.info.backend`, `gpu.features` (no `Baseline`) and `gpu.limits`. The driver is a
module of its own, so a browser with WebGPU never loads it.

A page has one device, on the first of `canvases`; the others are filled from it. When the browser takes the
context away `gpu.lost` is set, and `ig.gpu.start` finds an adapter again once it is given back.

`openWebGl({ check: true })` asks WebGL for an error after every command and reports it as a fault that names the
command. It is slow: use it to find a mistake.

`blood run webgl <file.wgsl> <vertex|fragment> <entry point>` prints the GLSL of an entry point.

## How it works

`driver.blood` walks a stream. What a page would pay for a thousand times a frame is kept small:

- **State** (`state.blood`): the context is only told what it does not know. A second draw with the same pipeline
  and other uniforms is two calls.
- **Vertex arrays** (`arrays.blood`): one for each set of buffers and offsets drawn with. A base vertex or first
  instance, which WebGL2 lacks, reads the buffers from further on: another vertex array. What is culled anew every
  frame reads from other offsets every frame, so its draws take one of the same buffers that nothing has used of late
  and point it at theirs. Past 1024 of them the idle ones go.
- **Programs** (`programs.blood`): texts, translations, shaders and programs are shared by what is in them, and
  live as long as a pipeline does. They link beside the frame where the browser can.
- **Bind groups** are lists of what they bind; a pipeline layout gives each binding its slot (`draws.blood`).
- **Uploads** (`textures.blood`): large ones pass through a buffer, and fill the texture at the next submission.
- **Answers** wait behind a fence, one a stream, so that nothing stalls.

`web.js` decides nothing: it is a table of WebGL's functions with numbers for objects. `Gl` (`gl.blood`) is the same
table as Blood sees it, which `gl_tests.blood` replaces with one that writes down what it is asked.

## What WebGL2 cannot do

Each is a fault that says so, and what is drawn besides it goes on: compute shaders, storage buffers and textures,
indirect draws, timestamps, textures of several samples a texel in shaders, arrays of cube maps, a view in another
format, the stencil alone, more than 8 vertex buffers or 252 bytes a vertex, two samplers for one texture in one
program, a base vertex where the shader asks for the vertex index, and targets that blend differently in a browser
without `OES_draw_buffers_indexed`.

Of WGSL what nothing in the engine uses is refused by name too: `modf`, `frexp`, `quantizeToF16`,
`dot4U8Packed` and its kind, `pack4xI8` and its kind, `textureSampleBaseClampToEdge`,
`atomicCompareExchangeWeak`, `f16`, and arrays an `override` sizes.

A bind group layout with a storage buffer in it keeps its other bindings: the storage one is refused, and shaders
that do not read it draw.

Whether a texture is an array or a cube has to be said when it is made, which WebGPU leaves to its views: the first
view made of it in the same stream decides, so make the two together. Without one it is an array, six square layers
too. Texels of BGRA are drawn, sampled and copied between textures; written or read back they are refused, WebGL2
having no name for their order. An inset larger than the first canvas is cut to it.

## Tests

`blood test webgl` checks the translation, and the driver call by call. What it draws is checked in a browser, by
`oracle/webgl/browser/run.mjs` (its first lines list the commands):

- `pictures`: 23 pictures, among them those of `ig.gpu`'s own browser test, against what WebGPU drew.
- `programs`: every stage the renderer has for WebGL2, compiled and linked.
- `lost`: the context taken away and given back.
- `bench`: a thousand draws a frame, against the Rust's `integra-webgl` in the same browser.
