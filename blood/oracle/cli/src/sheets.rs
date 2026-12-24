//! What `regions.rs` makes of the game's figures: which regions their vertices are in, a camera fitted to some of
//! them, and the regions file. `cli/fixtures/sheets.txt`, held to by `cli/regions_tests.blood`.
#[path = "../../../../crates/cli/src/regions.rs"]
#[allow(dead_code)]
mod regions;

use integra_model::{Pose, Quat, Rigid, V3};
use regions::{CameraInfo, Cell, Lens, REGIONS, Sheet, all_in_view, fit, masks, posed, project, sidecar};

struct Disk;
impl integra_model::Files for Disk {
    fn read(&self, path: &str) -> Option<String> { std::fs::read_to_string(path).ok() }
    fn read_bytes(&self, path: &str) -> Option<Vec<u8>> { std::fs::read(path).ok() }
}

fn js(value: &impl serde::Serialize) -> String { serde_json::to_string(value).unwrap() }

fn fnv(bytes: impl Iterator<Item = u8>) -> u64 {
    bytes.fold(0xcbf29ce484222325, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

/// `data`: the game's data directory.
pub fn print(data: &str) {
    for recipe in ["../../integra/blood/oracle/model/coarse/kugutsu", "monsters/models/alpha-wolf"] {
        let baked = integra_model::bake_file(&format!("{data}/{recipe}.json"), &Disk).expect(recipe);
        let masks = masks(&baked);
        let points = posed(&baked, &Pose::rest(&baked.skeleton), None);
        let floats = points.iter().flat_map(|p| p.to_array()).flat_map(|x| (x + 0.0).to_le_bytes());
        println!("{recipe} {} {:016x} {:016x}", masks.len(), fnv(masks.iter().flat_map(|m| m.to_le_bytes())), fnv(floats));
        let mut cells = Vec::new();
        for (i, focus) in ["body", "head", "feet", "hand.l"].iter().enumerate() {
            let bit = REGIONS.iter().position(|r| r == focus).unwrap();
            let place = Rigid { rotation: Quat::from_rotation_y(i as f32 * 0.7), translation: V3::new(0.0, 0.1, 0.0) };
            let shown = points.iter().zip(&masks).filter(|(_, m)| *m >> bit & 1 == 1).map(|(p, _)| place.apply(*p));
            let framing = fit(shown.clone(), 0.6, 0.75, 0.08, 0.05);
            let camera = framing.camera(0.6);
            let lens = Lens::new(&camera, 300, 400);
            let rect = [300 * i as u32, 0, 300, 400];
            println!("{focus} {} {} {}", js(&framing.focus.to_array()), js(&framing.distance), all_in_view(shown, &lens, 0.05));
            cells.push(Cell {
                name: format!("{focus}/{i}"), view: focus.to_string(), frame: (i == 1).then_some(4),
                phase: (i == 1).then_some(0.35), action: (i == 2).then(|| "kick".to_string()), rect,
                camera: CameraInfo::from(&camera), regions: project(&points, &masks, &place, &lens, rect),
            });
        }
        let png = std::env::temp_dir().join("sheet.png");
        let sheet = Sheet { regions: 1, image: "sheet.png".into(), size: [1200, 400], cells };
        let written = sheet.write(&png).unwrap();
        assert_eq!(written, sidecar(&png));
        println!("{}", std::fs::read_to_string(written).unwrap());
        for name in ["body/0", "feet/kick", "feet/kick/foot.r", "head/1/face", "head/1/tail", "nose"] {
            println!("{name}: {}", sheet.find(name).map_or_else(|why| why, |rect| js(&rect)));
        }
    }
}
