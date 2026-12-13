//! How much shader work a renderer's startup costs on this backend, and a rebuild of every
//! pipeline (a change of multisampling). A measurement, not a check: run it on demand with
//!
//!   INTEGRA_BACKEND=webgl scripts/soft.sh cargo test -p integra-webgl --test startup -- --ignored --nocapture

use std::time::Instant;

#[test]
#[ignore = "a measurement; run on demand"]
fn startup_shader_work() {
    if std::env::var("INTEGRA_BACKEND").as_deref() != Ok("webgl") {
        eprintln!("skipped: set INTEGRA_BACKEND=webgl to build the renderer on integra-webgl");
        return;
    }
    let before = integra_webgl::shader_work();
    let start = Instant::now();
    let mut renderer = match pollster::block_on(integra_render::Renderer::headless(64, 64, integra_render::Settings::default())) {
        Ok(renderer) => renderer,
        Err(error) => {
            eprintln!("skipped: {error}");
            return;
        }
    };
    let built = start.elapsed();
    let startup = integra_webgl::shader_work() - before;
    println!("startup: {built:?} wall\n{startup:#?}");

    let mut settings = renderer.settings();
    settings.msaa = !settings.msaa;
    let before = integra_webgl::shader_work();
    let start = Instant::now();
    pollster::block_on(renderer.set_settings(settings));
    let rebuilt = start.elapsed();
    let rebuild = integra_webgl::shader_work() - before;
    println!("rebuild (msaa {}): {rebuilt:?} wall\n{rebuild:#?}", settings.msaa);
}
