// Adapt the two archived replays to the same executable. All edits are in the scratch build.
import fs from 'node:fs'
import assert from 'node:assert/strict'
const root = 'head/crates/render/src/'
const get = p => fs.readFileSync(p, 'utf8')
const edit = (file, fn) => {
    const s = get(root + file)
    const result = fn(s)
    assert.notEqual(s, result, file)
    fs.writeFileSync(root + file, result)
}
edit('shaders/static_mesh/unpacked.wgsl', s => s.replace('    out.params.z = 0.0;', '    // The port reads this material tag.'))
const baseline = process.argv[2] === 'baseline'
if (baseline) {
    edit('encode.rs', s => s.replace('let surface_view = surface_texture.texture.create_view',
        'self.profiler.mark("surface view");\n        let surface_view = surface_texture.texture.create_view')
        .replaceAll('let commands = encoder.finish();', 'self.profiler.mark("encoder finish");\n        let commands = encoder.finish();'))
} else {
edit('static_mesh/chunks.rs', s => s.replace('let positions = (!xyz.is_empty())',
    'let positions = (!xyz.is_empty() && std::env::var_os("GZF_WIDE_DEPTH").is_none())') + `
impl crate::Renderer {
    pub fn chunk_stats(&self) -> (usize, u32) {
        self.meshes.multi.as_ref().map_or((0,0), |m| {
            (m.runs.iter().map(Vec::len).sum(), m.runs.iter().flatten().map(|r| r.count).sum())
        })
    }
}
`)
}
let s = get('gzf_look.rs')
function replace(a,b) {
    assert.ok(s.includes(a),a)
    s = s.replace(a,b)
}
replace('    let mut r = match &bench {', '    let offscreen=std::env::var_os("GZF_WINDOW").is_none();\n    let mut r = match &bench {\n        _ if offscreen => pollster::block_on(Renderer::headless(W,H,settings)).unwrap(),')
replace('        events: EventLoop', '        pending: usize,\n        events: EventLoop')
replace('window: Arc<Window>,', 'window: Option<Arc<Window>>,')
replace('let window = events', 'let window = std::env::var_os("GZF_WINDOW").map(|_| events')
replace('                .unwrap();\n            events.pump', '                .unwrap());\n            events.pump')
replace('Bench { events, window: Arc::new(window)', 'Bench { pending: 0, events, window: window.map(Arc::new)')
replace('pending: usize,', 'pending: usize, drain: bool,')
replace('pending: 0,', 'pending: 0, drain: std::env::var_os("GZF_DRAIN").is_some(),')
replace('        cpu: f32,', '        cpu: f32, wait: f32,')
const begin = s.indexOf('            let mut gpu = pollster')
const end = s.indexOf('        pub fn frame(', begin)
assert.ok(begin >= 0 && end > begin)
replace(s.slice(begin, end), `            let mode = match std::env::var("GZF_PRESENT").as_deref() {
                Ok("mailbox") => wgpu::PresentMode::Mailbox,
                Ok("fifo") => wgpu::PresentMode::Fifo,
                _ => wgpu::PresentMode::AutoNoVsync,
            };
            pollster::block_on(Gpu::surface_with_present_mode(self.window.clone().unwrap().into(), w, h, mode)).unwrap()
        }

`)
edit('gpu.rs', s => s.replace('config.present_mode = present_mode;', `println!("SURFACE {:?} available={:?} latency={}", present_mode, capabilities.present_modes, config.desired_maximum_frame_latency);
        if matches!(present_mode, wgpu::PresentMode::Mailbox | wgpu::PresentMode::Fifo) {
            assert!(capabilities.present_modes.contains(&present_mode));
        }
        config.present_mode = present_mode;`))
replace('measured: bool) {\n            self.events.pump_app_events(Some(Duration::ZERO), &mut Pump);',
    'measured: bool, n:usize) {\n            if self.window.is_some() {self.events.pump_app_events(Some(Duration::ZERO), &mut Pump);}')
replace('            let end = Instant::now();', `            let rendered = Instant::now();
            self.pending += 1;
            let wait = if self.drain || (self.window.is_none() && (self.pending == 8 || i+1 == n)) {
                r.finish().unwrap();
                self.pending = 0;
                rendered.elapsed().as_secs_f32()*1e3
            } else { 0.0 };
            let end = Instant::now();`)
replace('cpu: (end - start).as_secs_f32() * 1e3,','cpu: (rendered - start).as_secs_f32() * 1e3, wait,')
replace('if let Some(t) = r.gpu_timings() {','for t in r.take_bench_timings() {')
replace('            fs::write(path, csv).unwrap();', String.raw`            fs::write(path, csv).unwrap();
            let mut work=String::from("shot,frame,acquire,present,prepare,bundle,finish,submit,work,wait\n");
            for row in &self.rows {
                let phases=&self.cpu[&row.number];
                let t=|label:&str|phases.iter().find(|p|p.0==label).map_or(0.,|p|p.1);
                work+=&format!("{},{},{},{},{},{},{},{},{},{}\n",row.shot,row.frame,t("acquire"),t("present"),t("prepare meshes"),t("prepare main bundle"),t("encoder finish"),t("submit"),row.cpu-t("acquire")-t("present"),row.wait);
            }
            fs::write(path.with_extension("work.csv"),work).unwrap();`)
replace('                b.frame(&mut r, &frame, id, i, measured);', `                b.frame(&mut r, &frame, id, i, measured, n);
                if measured && i == n / 2 {
                    println!("FRAME {} {:?} {:?} {:?}",id,r.frame_stats().size,r.cull_stats(),r.frame_stats().passes);
                }
                if offscreen && !measured && [n/4,n/2,3*n/4].contains(&i) {
                    use std::hash::{DefaultHasher, Hasher};
                    let mut h=DefaultHasher::new();
                    let rgba=r.read_image().unwrap();
                    assert_eq!(rgba.len(),1920*1080*4);
                    h.write(&rgba);
                    println!("PIXELS {id} {i} {:016x}",h.finish());
                }`)
replace('                    h.write(&rgba);',`                    h.write(&rgba);
                    if let Some(dir) = std::env::var_os("GZF_PIXELS") {
                        let file=Path::new(&dir).join(format!("{id}-{i}.rgba"));
                        if std::env::var_os("GZF_SAVE_REFERENCE").is_some() { fs::write(&file,&rgba).unwrap(); }
                        let reference=fs::read(&file).unwrap();
                        assert_eq!(reference.len(), rgba.len());
                        let mut changed=0usize;
                        let mut peak=0u8;
                        let mut total=0usize;
                        let mut above=0usize;
                        for (a,b) in reference.chunks_exact(4).zip(rgba.chunks_exact(4)) {
                            let mut d=0;
                            for k in 0..3 {
                                d=d.max(a[k].abs_diff(b[k]));
                                total+=a[k].abs_diff(b[k]) as usize;
                            }
                            changed+=usize::from(d>0);
                            above+=usize::from(d>2);
                            peak=peak.max(d);
                        }
                        println!("DIFF {id} {i} {changed} {above} {peak} {total}");
                    }`)
if (!baseline) {
replace('                    println!("FRAME', '                    println!("CHUNKS {id} {:?}", r.chunk_stats());\n                    println!("FRAME')
replace('    groups\n        .into_iter()', `    if std::env::var_os("GZF_CHUNKS").is_some() {
        let cells = groups.into_iter().collect::<Vec<_>>();
        let mut pieces = (0..cells.len()).map(|_|None).collect::<Vec<_>>();
        for kind in 0..=8 {
            if kind==6 || kind==7 {continue}
            let indices = cells.iter().enumerate().filter(|(_,((_,_,k),_))|
                (if (5..=7).contains(k) {5} else {*k}) == kind).map(|(i,_)|i).collect::<Vec<_>>();
            let chunks = indices.iter().map(|&i| (cells[i].1.vs.as_slice(),cells[i].1.ix.as_slice())).collect::<Vec<_>>();
            let meshes = match kind {
                5 => r.upload_mesh_chunks(&chunks,Shading::Ground),
                8 => chunks.iter().map(|&(v,i)|r.upload_mesh(v,i,Shading::Water)).collect(),
                _ => r.upload_textured_chunks(&chunks,maps[["ground","road","paving","roof","other"][kind]]).unwrap(),
            };
            for (i,mesh) in indices.into_iter().zip(meshes) {
                let mut obj=placement(origin);
                if kind < 5 {obj.color=[1.;4];}
                pieces[i]=Some(Piece{ mesh, pos:[obj], tris:cells[i].1.ix.len()/3 });
            }
        }
        return pieces.into_iter().map(Option::unwrap).collect();
    }
    groups
        .into_iter()`)
}
fs.writeFileSync(root+'../examples/gzf_look.rs',s)
