//! Opaque cuboid geometry for declared perimeters and sealed chambers.
use super::*;
use queries::{center, point, Geometry, Point, Queries, QueryError::Missing, QueryResult};
type Bounds = [i64; 6];
type Body = [f64; 6];

pub struct Perimeter {
    bounds: Bounds,
    cuboids: Vec<(Bounds, bool)>,
    outside: Value,
    chamber: Option<Bounds>,
    entities: Vec<Body>,
    advanced: bool,
    initialization: Value,
    slime: Value,
}
fn contains(b: Bounds, p: Point) -> bool {
    (0..3).all(|i| (b[i]..=b[i + 3]).contains(&p[i]))
}
fn encloses(b: Bounds, q: Bounds) -> bool {
    (0..3).all(|i| b[i] <= q[i] && q[i + 3] <= b[i + 3])
}
pub fn bounds(v: &Value) -> Result<Bounds> {
    let error = "Expected inclusive integer cuboid.";
    let b: Bounds = serde_json::from_value(v.clone()).map_err(|_| error)?;
    if b.iter().any(|n| n.unsigned_abs() > 30000000) || (0..3).any(|i| b[i] > b[i + 3]) {
        return Err(error.into());
    }
    if b[1] < 0 || b[4] > 255 {
        return Err("Cuboid Y outside0..255.".into());
    }
    Ok(b)
}
fn exact(v: &Value, keys: &[&str]) -> bool {
    v.as_object()
        .is_some_and(|o| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k)))
}
fn populated(q: &Queries, x: i64, z: i64) -> bool {
    q.loaded.contains(&[x, z]) && q.scene["population"][format!("{x},{z}")] == true
}
impl Perimeter {
    fn new(base: &Value) -> Result<Self> {
        if !exact(base, &["schema", "scene", "geometry"]) || base["schema"] != "quad-perimeter-v1" {
            return Err("Expected quad-perimeter-v1 scene and geometry.".into());
        }
        let scene = &base["scene"];
        scene_validate::validate(scene)?;
        let g = &base["geometry"];
        if !exact(g, &["bounds", "cuboids", "outside_list", "provenance"]) {
            return Err(
                "Declare finite bounds, opaque cuboids, outside_list and provenance.".into(),
            );
        }
        Self::parse(scene, g, false)
    }
    pub fn general(scene: &Value, g: &Value) -> Result<Self> {
        let keys = [
            "bounds",
            "cuboids",
            "chamber",
            "entity_boxes",
            "outside_list",
            "provenance",
        ];
        if !g.as_object().is_some_and(|o| {
            keys.iter().all(|k| o.contains_key(*k))
                && o.keys().all(|k| {
                    keys.contains(&k.as_str())
                        || matches!(k.as_str(), "initialization" | "slime_context")
                })
        }) {
            return Err(
                "Geometry requires bounds/cuboids/chamber/entity_boxes/outside_list/provenance."
                    .into(),
            );
        }
        let init = &g["initialization"];
        if !init.is_null() {
            if !exact(init, &["clamped_additional_difficulty", "halloween"])
                || !init["halloween"].is_boolean()
                || !init["clamped_additional_difficulty"]
                    .as_f64()
                    .is_some_and(|v| (0.0..=1.0).contains(&v))
            {
                return Err(
                    "Initialization requires explicit difficulty0..1 and boolean Halloween state."
                        .into(),
                );
            }
            if scene.get("initialization").is_some_and(|o| {
                !o.as_object()
                    .is_some_and(|map| map.values().all(|v| v == init))
            }) {
                return Err("Uniform initialization contradicts declared position facts.".into());
            }
        }
        let slime = &g["slime_context"];
        if !slime.is_null()
            && (!exact(slime, &["world_seed", "terrain", "biome"])
                || slime["terrain"] != "DEFAULT"
                || slime["biome"] != "plains"
                || !slime["world_seed"]
                    .as_str()
                    .is_some_and(|s| s.parse::<i64>().is_ok_and(|v| v.to_string() == s)))
        {
            return Err("Slime context requires actual signed64 world seed, DEFAULT terrain and Plains biome.".into());
        }
        Self::parse(scene, g, true)
    }
    fn parse(scene: &Value, g: &Value, advanced: bool) -> Result<Self> {
        if g["provenance"].as_str().is_none_or(|s| s.trim().is_empty()) {
            return Err(if advanced {
                "Geometry provenance required."
            } else {
                "Geometry provenance required; synthetic boxes are not natural huts."
            }
            .into());
        }
        let area = bounds(&g["bounds"])?;
        let huts = scene["huts"].as_array().ok_or("Missing huts")?;
        let mut chamber = None;
        if advanced {
            let c = bounds(&g["chamber"])?;
            if area[1] != 0 || area[4] != 255 {
                return Err("Complete Y0..255 geometry required.".into());
            }
            if !encloses(area, c) {
                return Err("Chamber outside geometry bounds.".into());
            }
            chamber = Some(c);
        } else {
            if huts.len() != 4 {
                return Err("Declare exactly four structure boxes.".into());
            }
            for hut in huts {
                let entries = &scene["species_lists"][hut["list_id"].as_str().unwrap_or_default()];
                if entries.as_array().is_none_or(|a| a.len() != 1)
                    || entries[0]["species"] != "Witch"
                    || entries[0]["weight"] != 1
                {
                    return Err("Each perimeter hut requires native singleton Witch list.".into());
                }
            }
        }
        if g["outside_list"]
            .as_str()
            .is_none_or(|s| scene["species_lists"].get(s).is_none())
        {
            return Err(if advanced {
                "Unknown outside biome list."
            } else {
                "Declare actual outside biome list."
            }
            .into());
        }
        let items = g["cuboids"]
            .as_array()
            .filter(|a| a.len() <= 1000)
            .ok_or(if advanced {
                "At most1000 opaque cuboids."
            } else {
                "At most1000 disjoint cuboids."
            })?;
        let mut cuboids: Vec<(Bounds, bool)> = vec![];
        for item in items {
            if !exact(item, &["box", "material"])
                || !matches!(item["material"].as_str(), Some("stone" | "bedrock"))
            {
                return Err(if advanced {
                    "Only opaque stone/bedrock cubes; portals remain unsupported."
                } else {
                    "Only explicit opaque full stone/bedrock cubes supported."
                }
                .into());
            }
            let b = bounds(&item["box"])?;
            if !encloses(area, b) {
                return Err(if advanced {
                    "Cuboid outside bounds."
                } else {
                    "Cuboid outside geometry bounds."
                }
                .into());
            }
            if cuboids
                .iter()
                .any(|(o, _)| (0..3).all(|i| o[i] <= b[i + 3] && b[i] <= o[i + 3]))
            {
                return Err(if advanced {
                    "Overlapping cuboids."
                } else {
                    "Overlapping cuboids are ambiguous."
                }
                .into());
            }
            let bedrock = item["material"] == "bedrock";
            if !advanced
                && !bedrock
                && !huts.iter().any(|h| {
                    bounds(&h["box"]).is_ok_and(|hut| {
                        encloses(hut, [b[0], b[4] + 1, b[2], b[3], b[4] + 1, b[5]])
                    })
                })
            {
                return Err("Spawnable upper face outside actual declared hut boxes; use bedrock for roofs/outside floor.".into());
            }
            cuboids.push((b, bedrock));
        }
        if area[1] != 0 || area[4] != 255 {
            return Err("Geometry bounds must cover Y0..255 for complete heightmaps.".into());
        }
        let mut entities = vec![];
        if let Some([x, y, z, right, top, back]) = chamber {
            let error = "Supply finite existing entity AABBs.";
            entities = serde_json::from_value::<Vec<Body>>(g["entity_boxes"].clone())
                .map_err(|_| error)?;
            if entities.len() > 1000
                || entities.iter().any(|b| {
                    b.iter().any(|v| v.abs() > 30000000.) || (0..3).any(|i| b[i] >= b[i + 3])
                })
            {
                return Err(error.into());
            }
            if y != 0 {
                return Err("Laboratory chamber must start at Y0.".into());
            }
            let walls = [
                [x, 0, z, right, 0, back],
                [x, top, z, right, top, back],
                [x, 1, z, x, top - 1, back],
                [right, 1, z, right, top - 1, back],
                [x + 1, 1, z, right - 1, top - 1, z],
                [x + 1, 1, back, right - 1, top - 1, back],
            ];
            if walls
                .iter()
                .any(|w| !cuboids.iter().any(|(b, _)| encloses(*b, *w)))
            {
                return Err("Declare complete opaque laboratory floor/roof/walls.".into());
            }
        }
        Ok(Self {
            bounds: area,
            cuboids,
            outside: g["outside_list"].clone(),
            chamber,
            entities,
            advanced,
            initialization: g["initialization"].clone(),
            slime: g["slime_context"].clone(),
        })
    }
    fn collision(
        &self,
        q: &Queries,
        [x, y, z]: Point,
        species: &str,
        after: bool,
    ) -> QueryResult<bool> {
        let variant = q.ordinal.checked_sub(1).and_then(|i| q.variants.get(&i));
        let (width, height): (f32, f32) = match species {
            "Witch" => (0.6, 1.95),
            "Skeleton" if self.advanced => (0.6, 1.99),
            "Creeper" if self.advanced => (0.6, 1.7),
            "Zombie" if self.advanced => (0.6, 1.95),
            "Spider" if self.advanced => (1.4, 0.9),
            "Slime" if self.advanced && after => {
                let size = variant
                    .and_then(|v| v["slime_size"].as_u64())
                    .filter(|n| matches!(n, 1 | 2 | 4))
                    .ok_or_else(|| Missing("Slime.initialized_size_required".into()))?;
                let n = 0.51000005_f32 * size as f32;
                (n, n)
            }
            "Slime" if self.advanced => (0.6, 1.8),
            _ => {
                return Err(Missing(
                    "physical_collision.only_fresh_unmounted_Witch".into(),
                ))
            }
        };
        let scale = if species != "Witch" && after && variant.is_some_and(|v| v["child"] == true) {
            0.5
        } else {
            1.
        };
        let half = f64::from(width) * scale / 2.;
        let (x, z) = (center(x), center(z));
        let body = [
            x - half,
            y as f64,
            z - half,
            x + half,
            y as f64 + f64::from(height) * scale,
            z + half,
        ];
        let chunks = |i: usize| {
            (body[i] / 16.).floor() as i64..=(body[i + 3].next_down() / 16.).floor() as i64
        };
        for cx in chunks(0) {
            for cz in chunks(2) {
                if !populated(q, cx, cz) {
                    return Err(Missing(
                        "physical_collision.requires_loaded_populated_neighbor".into(),
                    ));
                }
            }
        }
        let b = &q.scene["border"];
        if body[0] < b[0].as_f64().unwrap()
            || body[3] > b[2].as_f64().unwrap()
            || body[2] < b[1].as_f64().unwrap()
            || body[5] > b[3].as_f64().unwrap()
        {
            return Err(Missing(
                "physical_collision.world_border_entity_edge".into(),
            ));
        }
        let intersects = |b: &Body| (0..3).all(|i| body[i] < b[i + 3] && b[i] < body[i + 3]);
        Ok(!self.entities.iter().any(intersects)
            && !self.cuboids.iter().any(|(b, _)| {
                intersects(&std::array::from_fn(|i| {
                    b[i] as f64 + if i >= 3 { 1. } else { 0. }
                }))
            }))
    }
}

impl Geometry for Perimeter {
    fn lookup(&mut self, state: &Queries, name: &str, p: Point) -> QueryResult<Value> {
        if let Some(c) = self.chamber {
            if matches!(name, "lighting" | "living_support") {
                if !(0..3).all(|i| c[i] < p[i] && p[i] < c[i + 3]) {
                    return Err(Missing(
                        "sealed_chamber.light_query_outside_dark_interior".into(),
                    ));
                }
                return Ok(if name == "lighting" {
                    json!({"sky":0,"neighbor":0})
                } else {
                    json!({"light_brightness":0.0})
                });
            }
        }
        match state.lookup(name, p) {
            Err(Missing(_)) if name == "biomes" => Ok(self.outside.clone()),
            result => result,
        }
    }
    fn block(&mut self, _: &Queries, p: Point) -> QueryResult<Value> {
        if (0..256).contains(&p[1]) && !contains(self.bounds, p) {
            return Err(Missing(format!("perimeter.geometry.outside_bounds_{p:?}")));
        }
        let material = self.cuboids.iter().find(|(b, _)| contains(*b, p));
        let solid = material.is_some();
        Ok(
            json!({"normal_cube":solid,"block_normal_cube":solid,"power":false,"liquid":false,"rail":false,"top_solid":solid,"forbidden_support":material.is_some_and(|(_,bedrock)|*bedrock),"can_entity_spawn":solid}),
        )
    }
    fn before_answer(&mut self, q: &mut Queries, event: &Value) -> QueryResult<Option<String>> {
        let p @ [x, y, z] = point(&event["position"])?;
        let boundary = event["boundary"].as_str().unwrap_or_default();
        let species = event["species"].as_str().unwrap_or_default();
        let reply = match boundary {
            "column_height" => {
                if !contains(self.bounds, [x, 0, z]) {
                    return Err(Missing("perimeter.column.outside_bounds".into()));
                }
                let height = self
                    .cuboids
                    .iter()
                    .filter(|(b, _)| b[0] <= x && x <= b[3] && b[2] <= z && z <= b[5])
                    .map(|(b, _)| b[4] + 1)
                    .max()
                    .unwrap_or(0);
                q.scene["columns"][format!("{x},{z}")] = json!(height);
                return Ok(None);
            }
            "collision" | "collision_after_initialization" if self.chamber.is_some() => self
                .collision(q, p, species, boundary != "collision")?
                .to_string(),
            "slime_context" | "slime_support" if self.advanced => {
                if !populated(q, x.div_euclid(16), z.div_euclid(16)) {
                    return Err(Missing("Slime.requires_loaded_populated_chunk".into()));
                }
                if self.slime.is_null() {
                    return Err(Missing(
                        "Slime.actual_world_seed_and_DEFAULT_Plains_context_required".into(),
                    ));
                }
                if boundary == "slime_context" {
                    self.slime["world_seed"].as_str().unwrap().to_string()
                } else {
                    self.block(q, [x, y - 1, z])?;
                    "true".into()
                }
            }
            "initialization_facts" if !self.initialization.is_null() => {
                if !populated(q, x.div_euclid(16), z.div_euclid(16)) {
                    return Err(Missing(
                        "initialization.requires_loaded_populated_chunk".into(),
                    ));
                }
                let difficulty = self.initialization["clamped_additional_difficulty"]
                    .as_f64()
                    .unwrap() as f32;
                format!(
                    "{:08x} {}",
                    difficulty.to_bits(),
                    self.initialization["halloween"]
                )
            }
            "gaussian_strict_multiplier"
                if self.advanced && q.scene["entity_policy"]["strict_math"] == "pinned_jdk8" =>
            {
                strict::general_multiplier(species)
            }
            _ => return Ok(None),
        };
        Ok(Some(reply))
    }
}
pub fn validate(base: &Value) -> Result<()> {
    Perimeter::new(base).map(drop)
}
pub fn physical(
    base: &Value,
    chamber: &Value,
    entities: &Value,
    registered: Option<&scene::RegisteredPass>,
) -> Result<(Value, String)> {
    let mut geometry = Perimeter::new(base)?;
    geometry.chamber = Some(bounds(chamber)?);
    geometry.entities = serde_json::from_value(entities.clone())?;
    // Candidate ranking only needs the canonical event bytes for its digest.
    // Avoid retaining a tree of JSON objects for every active trajectory.
    let mut events = String::from("[");
    let result = scene::calculate_with_events(
        &base["scene"],
        Some(&mut geometry),
        false,
        false,
        registered,
        |event| {
            if events.len() > 1 {
                events.push_str(", ");
            }
            events.push_str(&dumps(&event, true, false));
        },
    )?;
    events.push(']');
    Ok((result, events))
}
pub fn run(
    path: &Path,
    output: &Path,
    registered: Option<&scene::RegisteredPass>,
) -> Result<Value> {
    let (binding, request) = scene::read_request(path)?;
    let mut geometry = Perimeter::new(&request)?;
    let mut result = scene::calculate(
        &request["scene"],
        Some(&mut geometry),
        false,
        true,
        registered,
    )?;
    result["perimeter_request"] = request;
    result["boundary"]=json!("Declared four-box opaque-cube perimeter; explicit lighting/collision facts required. No native membership or sustained production claim.");
    result["witch_insertions"] = if result["status"] == "unavailable" {
        Value::Null
    } else {
        json!(result["inserted_entities"].as_array().unwrap().len())
    };
    let plan = format!(
        "Quad Witch declared perimeter\n{}\n",
        dumps(&result, true, true)
    );
    scene::save(
        output,
        &result,
        plan,
        json!([result["boundary"]]),
        Some(&binding),
    )
}
