# ig.gpu

The GPU behind one interface: what the `wgpu` crate is to the Rust renderer. A `Gpu` turns descriptors into
handles and lists of commands into pictures, over wgpu-native on a computer and WebGPU in a browser.

**Everything is recorded.** Making a buffer, writing to it, drawing and releasing only append words to a list, so
they need no capability, call nobody and allocate nothing once the lists have grown. `flush` hands the list over.
Only what talks to the driver `needs { ig.gpu.Driver }`: `start`, `open`, `close`, `flush`, `wait`,
`create_surface`, `acquire`. A renderer's own functions take `mut gpu: ig.gpu.Gpu` and need nothing.

## Using it

```
provide { ig.gpu.Driver } {
    let instance = ig.gpu.start(.{})?
    let adapter = instance.best() ?? { fail NoGpu {} }
    let gpu = instance.open(adapter)?            // every feature, and the full limits

    // Create. Names left out have defaults; handles are Copy numbers.
    let vertices = gpu.create_buffer_of("vertices", ig.gpu.BufferUsage.VERTEX, corners)
    let view = gpu.create_buffer(.{ size: 64, usage: ig.gpu.BufferUsage.UNIFORM | ig.gpu.BufferUsage.COPY_DST })
    let shader = gpu.create_shader(.{ label: "sky", wgsl: SKY_WGSL })
    let layout = gpu.create_bind_group_layout(.{ entries: [
        .{ binding: 0, stages: ig.gpu.ShaderStage.VERTEX, kind: ig.gpu.BindingKind.UNIFORM }
    ] })
    let group = gpu.create_bind_group(.{ layout, entries: [.{ binding: 0, resource: view.whole() }] })
    let pipeline = gpu.create_render_pipeline(.{
        label: "sky"
        layout: gpu.create_pipeline_layout(.{ groups: [layout] })
        vertex: .{ shader, name: "vertex" }
        fragment: .Some(.{ shader, name: "fragment" })
        buffers: [ig.gpu.VertexLayout.packed(.Vertex, 0, [.Float32x3, .Unorm8x4])]
        targets: [.{ format: .Rgba16Float, blend: .Some(ig.gpu.Blend.ALPHA) }]
        depth: .Some(.{ format: .Depth32Float, compare: .Greater })
    })

    // Upload: seen by whatever is submitted after it.
    gpu.write_buffer(view, 0, matrix)
    gpu.write_texture(.{ texture }, texels, .{}, .{ width: 256, height: 256 })

    // Record and submit. A pass must be ended; the compiler sees to it.
    let encoder = gpu.encoder("frame")
    let pass = encoder.render_pass(.{ color: [.{ view: target }], depth: .Some(.{ view: depth }) })
    pass.set_pipeline(pipeline)
    pass.set_bind_group(0, group)
    pass.set_vertex_buffer(0, vertices)
    pass.draw(36)
    pass.end(mut encoder)
    gpu.submit(move encoder)

    // Read back: the bytes come with a later flush.
    let readback = gpu.read_buffer(staging, 0, 256)   // made with MAP_READ | COPY_DST
    gpu.wait()                                        // tests; a game flushes and looks again next frame
    if gpu.read_state(readback) is .Ready { use(gpu.read_bytes(readback)) }
    gpu.release(readback)
    gpu.close()
}
```

- **Data**: `@derive(Copy, ig.gpu.Packed) struct Instance { .. }` has a tight little-endian layout, fields in
  order and no padding: write out what WGSL's alignment asks for. `write_in_place` lends the bytes to fill.
- **Frames**: `start` with `shows_on` offers only what can show on a window. `create_surface`, `configure` (again when
  the window changes), then each frame `match gpu.acquire(surface)`: `.Ready` is drawn (`surface_view`), presented and
  flushed; `.Suboptimal` too, and configured again after it; `.Outdated` is configured again and left out; `.Timeout`
  (a covered or hidden window as well) is only left out; `.Lost` needs another surface. A surface says what it can be:
  `surface_formats`, `surface_usages` (whether it can be copied from), `surface_transparent`.
- **Loading**: uploads wait in memory until a flush. `flush_past` between the pieces of what is large keeps it from
  being there whole a second time.
- **Letting go**: `release` forgets a handle; what still uses the thing keeps it. `destroy_buffer` and
  `destroy_texture` free the memory now. An old handle names nothing, even when its place is used again.
- **Several tasks**: an `Encoder` is plain data and can be recorded anywhere; only `submit` takes the `Gpu`.
- **Draws from both**: a bundle is recorded with the same `RenderPass`, from `gpu.begin_bundle`.
- **What a device can do**: `gpu.has(.TimestampQuery)`, `gpu.limit(.MaxBufferSize)`, `gpu.format_caps(format)`.
  `.Baseline` is all WebGPU promises; WebGL2 lacks it. Float targets are asked for with `format_caps`: some
  browsers without WebGPU draw into none.
- **Mistakes**: what the driver refuses is in `gpu.faults`, each once with a count; show them, then clear them.
  `push_error_scope` and `pop_error_scope` catch those of one piece of work. When `gpu.lost` is set, start again
  and make everything anew (in a browser, once `start` finds an adapter).
- **Pipelines** compile when they are flushed. `ahead: true` compiles beside the frames in a browser, and
  `pipeline_ready` says when it is done, also of one that was refused.

## Building

A package whose `main`, test or export provides the driver has `Dep { name: "ig.gpu", allow_ffi: true }`.

**On a computer** (Linux and macOS) `scripts/wgpu-native.sh` fetches the pinned library and checks its SHA-256.
It is loaded when `start` is called, from the first of: the file `$WGPU_NATIVE` names, beside the program, where
the system looks, `~/.cache/integra/wgpu-native-<version>/` (where the script puts it). Nothing is linked.
`software: true` opens only Mesa's software renderers and none of the GPU's libraries.
Tests: `gpu-run --cpu -- blood test gpu`; `gpu-run --cpu -- blood run gpu` lists the adapters. What a window says each
frame is tested on a driver of a few functions (`surface_tests.blood`), and on a real window where `DISPLAY` names an X
server (`window_tests.blood`; `Xvfb :77 -ac` is one). `web_check.mjs`, which the tests run under Node, does the same for
`web.js`.

**In a browser** the wasm package's manifest has `ffi: Ffi { common: Link { ld_flags: ["--allow-undefined"] } }`,
and the page opens the device before it starts the module; `web.js` begins with how. `scripts/gpu-web/build.sh`
makes a page that checks everything.

## Another backend

A backend is four functions, described in `driver.blood`, that carry out the stream `stream.blood` lays out:
`start`, `flush`, `take`, `stop`. One for WebGL2 is a script with what `openWebGpu` resolves to:

- `env`: `ig_gpu_start`, `ig_gpu_flush`, `ig_gpu_take` and `ig_gpu_stop`, which the module imports, and
  `attach(memory)`. The page chooses the script; the module does not know which it got, but for
  `gpu.info.backend`, `gpu.features` and `gpu.limits`, which the backend answers `Open` with.
- Ids are chosen by the module: a place in a table (low 20 bits) and which use of it (high 12). Creation names the
  id it makes, so a table of objects by place is all the bookkeeping there is.
- It leaves out `Baseline` from its features, and answers what it cannot do with a `Fault`, never by throwing.
- WGSL arrives as it is. A backend that needs GLSL finds it by the shader's label or text.

## Not covered

Of what the Rust renderer uses: the driver's pipeline cache (the Rust shares one in memory between the pipelines of a
run, and writes no file; wgpu-native has no function to make one or to hand it over), a layout taken from a pipeline (one test),
`LoadOp::DontCare` (clear instead: as cheap on a tiled GPU), and downlevel flags (`Baseline` and `format_caps` say
it). Of the rest of WebGPU: stencil, immediates, indirect dispatch, occlusion queries, copies from a buffer to a
texture (`write_texture` does it).

Native Windows is not written: the C functions are found with `dlopen`. On a computer wgpu-native ends the program
where it takes a mistake for fatal: submitting work whose buffer or texture was destroyed meanwhile, a bundle that
does not validate. A surface that cannot be what it is told is refused here before it gets there, and nothing but
letting go reaches a device that is gone; but a loss that wgpu-native first meets while it submits, waits or asks for a
frame is the end of the program too, where the Rust starts again. A window whose device goes between a frame's `acquire`
and its `present` keeps that surface.
