use flate2::{read::MultiGzDecoder, write::GzEncoder, Compression};
use std::{fmt::Write as _, fs, io::Read, path::Path};
use valence_nbt::{compound, Compound, List, Value};

mod detector;
mod text;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Pos = (i32, i32, i32);
type Block = (u8, i8);
type Marks = Vec<(Pos, Block)>;
const DETECTOR: &[u8] = include_bytes!("../reference/command-autosave-detector-1.12.schematic");
const LIMIT: &str =
    "Combined schematic exceeds supported dimensions; reduce the Y bound or view distance.";

pub struct Layout {
    pub player: Pos,
    pub grid: Pos,
    pub view: i32,
    pub mode: Mode,
}
#[derive(Clone, Copy)]
pub enum Mode {
    Fortune,
    Iron {
        village: Pos,
    },
    Mob {
        initial: Pos,
        attempts: [Pos; 4],
        bound: i32,
        species: &'static str,
    },
    Gold {
        portal: Pos,
        scheduled: bool,
    },
}

pub fn decode(data: &[u8]) -> Result<Compound> {
    let mut raw = Vec::new();
    MultiGzDecoder::new(data)
        .take(320_000_001)
        .read_to_end(&mut raw)?;
    if raw.len() > 320_000_000 {
        return Err(LIMIT.into());
    }
    let mut input = raw.as_slice();
    let (root, name) = valence_nbt::from_binary::<String>(&mut input)?;
    if name != "Schematic" || !input.is_empty() {
        return Err("Invalid schematic NBT".into());
    }
    Ok(root)
}

fn encode(root: &Compound) -> Result<Vec<u8>> {
    let mut gzip = GzEncoder::new(Vec::new(), Compression::fast());
    valence_nbt::to_binary(root, &mut gzip, "Schematic")?;
    Ok(gzip.finish()?)
}

struct Part {
    origin: Pos,
    size: Pos,
    root: Compound,
}
impl Part {
    fn new(bytes: &[u8], origin: Pos) -> Result<Self> {
        let root = decode(bytes)?;
        let dimension = |key: &str| match root.get(key) {
            Some(Value::Short(v)) if *v > 0 => Ok(i32::from(*v)),
            _ => Err("Invalid schematic dimension"),
        };
        let size = (
            dimension("Width")?,
            dimension("Height")?,
            dimension("Length")?,
        );
        if root.contains_key("AddBlocks") {
            return Err("High block IDs are not supported in the combined schematic".into());
        }
        if matches!(root.get("TileTicks"),Some(Value::List(v)) if !v.is_empty()) {
            return Err("Scheduled ticks are not supported by combined export".into());
        }
        Ok(Self { origin, size, root })
    }
}

struct Assembly {
    low: Pos,
    size: Pos,
    blocks: Vec<i8>,
    data: Vec<i8>,
    entities: Vec<Compound>,
    tiles: Vec<Compound>,
}

impl Assembly {
    fn new(parts: &[Part], marks: &Marks) -> Result<Self> {
        let (mut x, mut y, mut z) = parts[0].origin;
        let (mut ex, mut ey, mut ez) = (x, y, z);
        for ((a, b, c), (w, h, d)) in parts
            .iter()
            .map(|p| (p.origin, p.size))
            .chain(marks.iter().map(|m| (m.0, (1, 1, 1))))
        {
            x = x.min(a);
            y = y.min(b);
            z = z.min(c);
            ex = ex.max(a + w);
            ey = ey.max(b + h);
            ez = ez.max(c + d);
        }
        let (w, h, d) = (ex - x, ey - y, ez - z);
        if w.max(h).max(d) > 32767 || i64::from(w) * i64::from(h) * i64::from(d) > 150_000_000 {
            return Err(LIMIT.into());
        }
        let n = (w * h * d) as usize;
        Ok(Self {
            low: (x, y, z),
            size: (w, h, d),
            blocks: vec![0; n],
            data: vec![0; n],
            entities: vec![],
            tiles: vec![],
        })
    }
    fn index(&self, (x, y, z): Pos) -> usize {
        let (a, b, c) = self.low;
        (((y - b) * self.size.2 + z - c) * self.size.0 + x - a) as usize
    }
    fn place(
        &mut self,
        Part {
            origin: (x, y, z),
            size: (w, h, d),
            mut root,
        }: Part,
    ) -> Result<()> {
        let Some(Value::ByteArray(blocks)) = root.remove("Blocks") else {
            return Err("Missing Blocks".into());
        };
        let Some(Value::ByteArray(data)) = root.remove("Data") else {
            return Err("Missing Data".into());
        };
        if blocks.len() != w as usize * h as usize * d as usize || blocks.len() != data.len() {
            return Err("Incorrect schematic array length".into());
        }
        for (row, line) in blocks.chunks_exact(w as usize).enumerate() {
            let dst = self.index((x, y + row as i32 / d, z + row as i32 % d));
            for (i, &id) in line.iter().enumerate() {
                if id == 0 {
                    continue;
                }
                let meta = data[row * w as usize + i];
                if self.blocks[dst + i] != 0
                    && (self.blocks[dst + i], self.data[dst + i]) != (id, meta)
                {
                    return Err("Schematic components overlap with conflicting blocks".into());
                }
                self.blocks[dst + i] = id;
                self.data[dst + i] = meta;
            }
        }
        let delta = [x - self.low.0, y - self.low.1, z - self.low.2];
        for key in ["TileEntities", "Entities"] {
            let values = match root.remove(key) {
                Some(Value::List(List::Compound(v))) => v,
                Some(Value::List(v)) if v.is_empty() => continue,
                _ => return Err(format!("Invalid {key} list").into()),
            };
            for mut entity in values {
                if key == "TileEntities" {
                    for (k, n) in ["x", "y", "z"].into_iter().zip(delta) {
                        let Some(Value::Int(v)) = entity.get_mut(k) else {
                            return Err("Invalid tile position".into());
                        };
                        *v = v.checked_add(n).ok_or("Tile position overflow")?;
                    }
                    self.tiles.push(entity);
                } else {
                    let error = "Unsupported schematic entity; cannot safely relocate it";
                    if !matches!(entity.get("id"),Some(Value::String(s)) if s=="minecraft:villager")
                        || ["Passengers", "Leash", "UUID", "UUIDMost", "UUIDLeast"]
                            .iter()
                            .any(|k| entity.contains_key(*k))
                    {
                        return Err(error.into());
                    }
                    let Some(Value::List(List::Double(pos))) = entity.get_mut("Pos") else {
                        return Err(error.into());
                    };
                    if pos.len() != 3 {
                        return Err(error.into());
                    }
                    for (v, n) in pos.iter_mut().zip(delta) {
                        *v += f64::from(n)
                    }
                    self.entities.push(entity);
                }
            }
        }
        Ok(())
    }
    fn into_root(self) -> Compound {
        let (w, h, d) = self.size;
        compound! {
            "Width"=>w as i16,"Height"=>h as i16,"Length"=>d as i16,"Materials"=>"Alpha",
            "Blocks"=>Value::ByteArray(self.blocks),"Data"=>Value::ByteArray(self.data),
            "Entities"=>List::Compound(self.entities),"TileEntities"=>List::Compound(self.tiles),
        }
    }
}

struct Roof {
    min_x: i32,
    max_x: i32,
    min_z: i32,
    max_z: i32,
    control: Pos,
    spawn_y: i32,
    radius: i32,
    headroom: i32,
    attempts: [Pos; 4],
}

impl Roof {
    fn new(
        (x, y, z): Pos,
        attempts: [Pos; 4],
        bound: i32,
        species: &str,
        marks: &mut Marks,
    ) -> Result<Self> {
        if y + 3 >= bound - 2 {
            return Err("Height control: mob roof would change the modeled sampled-column bound; recalculate the candidate".into());
        }
        let (mut min_x, mut max_x, mut min_z, mut max_z) = (x, x, z, z);
        for (a, b, c) in attempts {
            if b != y {
                return Err("Missing or inconsistent mob roof spawn positions".into());
            }
            min_x = min_x.min(a);
            max_x = max_x.max(a);
            min_z = min_z.min(c);
            max_z = max_z.max(c);
            marks.push(((a, b - 1, c), (251, 5)));
        }
        min_x -= 15;
        max_x += 15;
        min_z -= 15;
        max_z += 15;
        for a in min_x..=max_x {
            for c in min_z..=max_z {
                marks.push(((a, y + 3, c), (44, 0)))
            }
        }
        let control = (x, bound - 2, z);
        marks.push((control, (1, 0)));
        marks.push(((x, bound - 1, z), (20, 0)));
        let radius = i32::from(matches!(species, "spider" | "slime"));
        let headroom = match species {
            "enderman" | "slime" => 3,
            "spider" => 1,
            _ => 2,
        };
        Ok(Self {
            min_x,
            max_x,
            min_z,
            max_z,
            control,
            spawn_y: y,
            radius,
            headroom,
            attempts,
        })
    }
    fn check(&self, a: &Assembly) -> Result<()> {
        for x in self.min_x..=self.max_x {
            for z in self.min_z..=self.max_z {
                for y in self.spawn_y - 1..self.spawn_y + 3 {
                    if a.blocks[a.index((x, y, z))] != 0 && !self.attempts.contains(&(x, y + 1, z))
                    {
                        return Err("Height control: a generated component crosses the roof interior or adds an unmodeled floor".into());
                    }
                }
            }
        }
        for (x, y, z) in self.attempts {
            for dx in -self.radius..=self.radius {
                for dz in -self.radius..=self.radius {
                    for dy in 0..self.headroom {
                        if a.blocks[a.index((x + dx, y + dy, z + dz))] != 0 {
                            return Err(
                                "Height control: generated block obstructs the mob body/headroom"
                                    .into(),
                            );
                        }
                    }
                }
            }
        }
        let (x, y, z) = self.control;
        for yy in y + 2..a.low.1 + a.size.1 {
            if a.blocks[a.index((x, yy, z))] != 0 {
                return Err(
                    "Height control column has a schematic block above the control block".into(),
                );
            }
        }
        Ok(())
    }
}

fn assemble(dir: &Path, layout: &Layout) -> Result<(Assembly, Option<Roof>)> {
    let Layout {
        player: (x, y, z),
        grid: (gx, gy, gz),
        view,
        mode,
    } = *layout;
    let grid = match mode {
        Mode::Gold {
            scheduled: true, ..
        } => "tile-tick-grid.schematic",
        Mode::Gold {
            scheduled: false, ..
        } => "xcom-original-grid.schematic",
        _ => "bullet-hopper-grid.schematic",
    };
    let mut parts = vec![Part::new(&fs::read(dir.join(grid))?, layout.grid)?];
    let mut marks = vec![];
    let mut roof = None;
    if let Mode::Gold { portal, scheduled } = mode {
        parts.push(Part::new(
            &fs::read(dir.join("portal-platform.schematic"))?,
            portal,
        )?);
        parts.push(Part::new(DETECTOR, detector::origin(layout))?);
        marks = detector::route(layout, scheduled)?;
    } else {
        let expected = match mode {
            Mode::Mob {
                initial,
                attempts,
                bound,
                species,
            } => {
                marks.push(((x, y - 1, z), (251, 0)));
                roof = Some(Roof::new(initial, attempts, bound, species, &mut marks)?);
                (
                    gx + 168,
                    if gy == 0 && y == 6 { 6 } else { gy + 7 },
                    gz - 24 + (1 - view) * 16,
                )
            }
            _ => (gx + 873, gy + 7, gz + 279),
        };
        if layout.player != expected {
            return Err(
                "Bullet grid player position does not match its supplied control platform".into(),
            );
        }
        if let Mode::Iron { village } = mode {
            parts.push(Part::new(
                &fs::read(dir.join("golem-village.schematic"))?,
                village,
            )?);
        }
        if parts
            .iter()
            .any(|p| p.origin.1 < 0 || p.origin.1 + p.size.1 > 256)
        {
            return Err(
                "Generated component at bullet grid lies outside the 1.12 build height".into(),
            );
        }
    }
    if marks.iter().any(|((_, y, _), _)| !(0..=255).contains(y)) {
        return Err(
            "Generated component at detector route lies outside the 1.12 build height".into(),
        );
    }
    let mut a = Assembly::new(&parts, &marks)?;
    for part in parts {
        a.place(part)?
    }
    for (p, (id, meta)) in marks {
        let i = a.index(p);
        if a.blocks[i] != 0 && (a.blocks[i], a.data[i]) != (id as i8, meta) {
            return Err(format!(
                "Generated component at {}, {}, {} conflicts with another schematic block",
                p.0, p.1, p.2
            )
            .into());
        }
        a.blocks[i] = id as i8;
        a.data[i] = meta;
    }
    if let Some(r) = &roof {
        r.check(&a)?
    }
    if matches!(mode, Mode::Gold { .. }) {
        a.tiles.push(compound! {
            "id"=>"minecraft:sign","x"=>x+1-a.low.0,"y"=>y-a.low.1,"z"=>z+1-a.low.2,
            "Text1"=>r#"{"text":"Player Spot"}"#,"Text2"=>r#"{"text":""}"#,
            "Text3"=>r#"{"text":""}"#,"Text4"=>r#"{"text":""}"#,
        });
    }
    Ok((a, roof))
}

pub fn finish(dir: &Path, layout: Layout, desktop_plans: bool) -> Result<()> {
    finish_with_checkpoint(dir, layout, desktop_plans, || Ok(()))
}

/// The final plan rename commits the combined files. Check cancellation
/// before that point so an interrupted export can drop both file sets.
pub fn finish_with_checkpoint(
    dir: &Path,
    layout: Layout,
    desktop_plans: bool,
    checkpoint: impl Fn() -> std::io::Result<()>,
) -> Result<()> {
    checkpoint()?;
    let path = dir.join("rng-finder-plan.txt");
    let mut plan = text::prepare(&layout, fs::read_to_string(&path)?);
    let (assembly, roof) = assemble(dir, &layout)?;
    checkpoint()?;
    let combined = text::combined(&layout, &assembly, roof.as_ref(), &plan, 0)?;
    // All components translate together, so local NBT stays identical across shifts.
    let mut shifted = Vec::new();
    if desktop_plans {
        let max = match layout.mode {
            Mode::Mob { .. } => 0,
            Mode::Gold { .. } => 128,
            _ => 160,
        };
        for shift in (32..=max).step_by(32) {
            if assembly.low.1 + assembly.size.1 + shift > 256 {
                return Err("Vertical shift outside the 1.12 build height".into());
            }
            let body = text::shifted(&plan, shift);
            let label = text::combined(&layout, &assembly, None, &body, shift)?;
            shifted.push((format!("rng-combined-plan-{shift}.txt"), label));
        }
    }
    let bytes = encode(&assembly.into_root())?;
    let mut outputs = vec![
        ("rng-combined.schematic", bytes.as_slice()),
        ("rng-combined-plan.txt", combined.as_bytes()),
    ];
    if matches!(layout.mode, Mode::Gold { .. }) {
        if !dir.join("autosave-detector.schematic").try_exists()? {
            outputs.push(("autosave-detector.schematic", DETECTOR))
        }
        plan.push_str("\nConnected CLI output: rng-combined.schematic; place using rng-combined-plan.txt. Do not place separate component schematics over that connected file.\n");
    } else {
        plan.push_str("\nConnected CLI output: rng-combined.schematic; place using rng-combined-plan.txt. The grid component already includes its detector; do not place it twice.\n");
    }
    outputs.extend(
        shifted
            .iter()
            .map(|(name, text)| (name.as_str(), text.as_bytes())),
    );
    let mut created = crate::OutputFiles::default();
    for (name, raw) in outputs {
        checkpoint()?;
        created.create(&dir.join(name), raw)?;
    }
    let tmp = dir.join(".rng-finder-plan.tmp");
    created.create(&tmp, plan)?;
    checkpoint()?;
    fs::rename(tmp, path)?;
    created.commit();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn java_strings_and_typed_lists() {
        let root = compound! {
            "name"=>"A\0😀",
            "empty"=>List::Compound(vec![]),
            "signed"=>Value::LongArray(vec![i64::MIN,-1,i64::MAX]),
            "float"=>-3.25_f32,
        };
        let encoded = encode(&root).unwrap();
        let mut raw = vec![];
        MultiGzDecoder::new(encoded.as_slice())
            .read_to_end(&mut raw)
            .unwrap();
        // DataOutput.writeUTF encodes NUL and both UTF-16 surrogate units.
        assert!(raw
            .windows(11)
            .any(|b| b == [0, 9, 65, 192, 128, 237, 160, 189, 237, 184, 128]));
        assert_eq!(decode(&encoded).unwrap(), root);
        assert!(decode(&encoded[..encoded.len() - 2]).is_err());
    }

    #[test]
    fn negative_chunk_edges() {
        let layout = Layout {
            player: (-1, 66, -17),
            grid: (0, 64, 0),
            view: 10,
            mode: Mode::Gold {
                portal: (0, 60, 0),
                scheduled: true,
            },
        };
        assert_eq!(detector::origin(&layout), (-16, 63, -182));
    }
}
