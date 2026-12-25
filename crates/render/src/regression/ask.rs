//! A shader's own functions asked for numbers: run in a compute pass, their answers read back.

/// A GPU with compute, or nothing where the tests have none.
pub(super) fn computer() -> Option<crate::Gpu> {
    let gpu = match pollster::block_on(crate::Gpu::headless(1, 1)) {
        Ok(gpu) => gpu,
        Err(error) => {
            eprintln!("skipped: {error}");
            return None;
        }
    };
    if crate::Tier::of(&gpu.adapter) < crate::Tier::High {
        eprintln!("skipped: no compute");
        return None;
    }
    Some(gpu)
}

/// The text of the function `name` in a shader's `source`.
pub(super) fn function<'a>(source: &'a str, name: &str) -> &'a str {
    let from = source.find(&format!("fn {name}(")).unwrap_or_else(|| panic!("no `{name}`"));
    &source[from..from + source[from..].find("\n}\n").expect("its end") + 3]
}

/// What `statements` leave in `out` (four numbers) for each `id` of a `side` by `side` square, row by
/// row. `library`: what they call. `bound`: what that reads, at its places from @binding(1) on.
pub(super) fn answers(gpu: &crate::Gpu, library: &str, statements: &str, side: u32, bound: &[wgpu::BindingResource]) -> Vec<[f32; 4]> {
    let source = format!(
        "{library}
         @group(0) @binding(0) var<storage, read_write> answers: array<vec4<f32>>;
         @compute @workgroup_size(1) fn main(@builtin(global_invocation_id) id: vec3<u32>) {{
             var out = vec4<f32>(0.0);
             {statements}
             answers[id.y * {side}u + id.x] = out;
         }}"
    );
    let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("asked"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("asked"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let bytes = u64::from(side * side) * 16;
    let answers = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("answers"),
        size: bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let read = crate::readback::buffer(&gpu.device, "answers read", bytes);
    let entries: Vec<_> = std::iter::once(answers.as_entire_binding())
        .chain(bound.iter().cloned())
        .enumerate()
        .map(|(i, resource)| wgpu::BindGroupEntry { binding: i as u32, resource })
        .collect();
    let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &entries,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(side, side, 1);
    }
    encoder.copy_buffer_to_buffer(&answers, 0, &read, 0, bytes);
    gpu.queue.submit([encoder.finish()]);
    read.map_async(wgpu::MapMode::Read, .., |mapped| mapped.expect("maps"));
    gpu.device.poll(wgpu::PollType::wait_indefinitely()).expect("polls");
    bytemuck::cast_slice(&read.get_mapped_range(..).expect("mapped")).to_vec()
}
