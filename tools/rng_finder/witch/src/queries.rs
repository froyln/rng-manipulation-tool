//! Boundary answers and insertion bookkeeping for an explicit Witch scene.

use crate::{java_random::JavaRandom, strict};
use regex::Regex;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

pub type Point = [i64; 3];
pub type QueryResult<T> = Result<T, QueryError>;

#[derive(Debug, PartialEq, Eq)]
pub enum QueryError {
    Missing(String),
    Invalid(String),
}

impl QueryError {
    pub fn missing(reason: impl Into<String>) -> Self {
        Self::Missing(reason.into())
    }

    pub fn invalid(reason: impl Into<String>) -> Self {
        Self::Invalid(reason.into())
    }
}

const BLOCK_FIELDS: [&str; 8] = [
    "normal_cube",
    "block_normal_cube",
    "power",
    "liquid",
    "rail",
    "top_solid",
    "forbidden_support",
    "can_entity_spawn",
];
const GROUND_SPECIES: &[&str] = &[
    "Witch",
    "Creeper",
    "Skeleton",
    "Zombie",
    "Spider",
    "CaveSpider",
    "Enderman",
    "Slime",
    "MagmaCube",
    "ZombieVillager",
    "Husk",
    "Stray",
    "WitherSkeleton",
    "Endermite",
    "Silverfish",
    "PigZombie",
    "Blaze",
    "Ghast",
    "GiantZombie",
    "Wither",
    "Dragon",
];
const REGISTRY_ERROR: &str = "Explicit unique canonical UUID registry required.";
static UUID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\z").unwrap()
});

pub trait Geometry {
    fn lookup(&mut self, state: &Queries, name: &str, pos: Point) -> QueryResult<Value> {
        state.lookup(name, pos)
    }

    fn block(&mut self, state: &Queries, pos: Point) -> QueryResult<Value> {
        let block = self.lookup(state, "blocks", pos)?;
        if !has_exact_fields(&block, &BLOCK_FIELDS)
            || BLOCK_FIELDS.iter().any(|&k| !block[k].is_boolean())
        {
            return Err(QueryError::invalid(format!(
                "Block requires explicit boolean native properties at {pos:?}"
            )));
        }
        Ok(block)
    }

    fn spawn_list(&mut self, state: &Queries, pos: Point) -> QueryResult<Value> {
        let hut = state.scene["huts"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|hut| {
                fixed_integers::<6>(&hut["box"]).is_some_and(|bounds| {
                    (0..3).all(|axis| (bounds[axis]..=bounds[axis + 3]).contains(&pos[axis]))
                })
            });
        let key = match hut {
            Some(hut) => hut["list_id"].clone(),
            None => self.lookup(state, "biomes", pos)?,
        };
        let key = key
            .as_str()
            .ok_or_else(|| QueryError::invalid("Invalid spawn-list identity."))?;
        state.scene["species_lists"]
            .get(key)
            .cloned()
            .ok_or_else(|| QueryError::missing(format!("species_lists.missing_identity_{key}")))
    }

    fn before_answer(
        &mut self,
        _state: &mut Queries,
        _query: &Value,
    ) -> QueryResult<Option<String>> {
        Ok(None)
    }
}

struct SceneGeometry;
impl Geometry for SceneGeometry {}

pub struct Queries {
    pub scene: Value,
    pub ordinal: usize,
    pub variants: BTreeMap<usize, Value>,
    pub inserted: Vec<Value>,
    pub loaded: BTreeSet<[i64; 2]>,
    added_uuids: BTreeSet<String>,
    construct_position: Option<Point>,
}

impl Queries {
    pub fn new(scene: &Value) -> Self {
        let loaded = scene["chunk_policy"]["loaded_and_sent"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(fixed_integers::<2>)
            .collect();
        Self {
            scene: scene.clone(),
            ordinal: 0,
            variants: BTreeMap::new(),
            inserted: Vec::new(),
            loaded,
            added_uuids: BTreeSet::new(),
            construct_position: None,
        }
    }

    pub fn lookup(&self, name: &str, pos: Point) -> QueryResult<Value> {
        let key = position_key(pos);
        self.scene[name]
            .get(&key)
            .cloned()
            .ok_or_else(|| QueryError::missing(format!("{name}.missing_at_{key}")))
    }

    pub fn is_loaded_populated(&self, chunk: [i64; 2]) -> bool {
        self.loaded.contains(&chunk) && self.scene["population"][chunk_key(chunk)] == true
    }

    pub fn subclass(&mut self, event: &Value) {
        if let Some(ordinal) = event["ordinal"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
        {
            self.variants.insert(ordinal, event.clone());
        }
    }

    pub fn answer(&mut self, query: &Value) -> crate::Result<String> {
        self.answer_with(query, &mut SceneGeometry)
    }

    pub fn answer_with(
        &mut self,
        query: &Value,
        geometry: &mut impl Geometry,
    ) -> crate::Result<String> {
        match self.answer_inner(query, geometry) {
            Ok(answer) => Ok(answer),
            Err(QueryError::Missing(reason)) => Ok(format!("unavailable:{reason}")),
            Err(QueryError::Invalid(message)) => Err(message.into()),
        }
    }

    fn answer_inner(&mut self, query: &Value, geometry: &mut impl Geometry) -> QueryResult<String> {
        if let Some(answer) = geometry.before_answer(self, query)? {
            return Ok(answer);
        }
        let pos = point(&query["position"])?;
        let boundary = string(&query["boundary"], "Missing scene query boundary.")?;
        let species = string(&query["species"], "Missing scene query species.")?;
        let scene = &self.scene;
        let entity = &scene["entity_policy"];
        if boundary == "placement" {
            let [min_x, min_z, max_x, max_z] = fixed_integers::<4>(&scene["border"])
                .ok_or_else(|| QueryError::invalid("Invalid border"))?;
            if !(min_x..max_x).contains(&pos[0]) || !(min_z..max_z).contains(&pos[2]) {
                return Ok("false".into());
            }
        }
        if !matches!(
            boundary,
            "category"
                | "distance"
                | "entity_state"
                | "gaussian_cache"
                | "gaussian_strict_multiplier"
                | "attribute_uuid"
                | "spawn_entity"
        ) {
            let [cx, cz] = chunk_at(pos);
            if !self.is_loaded_populated([cx, cz]) {
                return Err(QueryError::missing(format!(
                    "world_query.requires_loaded_populated_chunk_({cx}, {cz})"
                )));
            }
        }
        match boundary {
            "category" => {
                let c = &scene["category"];
                let chunks = c["counted_chunks"].as_i64().unwrap_or_default();
                let monsters = c["initial_monsters"].as_i64().unwrap_or_default();
                Ok(
                    if c["flags"][0] == true
                        && i128::from(monsters) <= 70 * i128::from(chunks) / 289
                    {
                        "open"
                    } else {
                        "closed"
                    }
                    .into(),
                )
            }
            "column_height" => {
                let key = format!("{},{}", pos[0], pos[2]);
                let height = scene["columns"].get(&key).ok_or_else(|| {
                    QueryError::missing(format!("populated_column_height.missing_at_{key}"))
                })?;
                let height = bounded_integer(height, 256)
                    .ok_or_else(|| QueryError::invalid("Column height must be0..256."))?;
                Ok(height.to_string())
            }
            "normal_cube" => boolean(geometry.block(self, pos)?["normal_cube"] == true),
            "distance" => self.distance(pos),
            "species_list" => {
                let list = geometry.spawn_list(self, pos)?;
                let entries = spawn_entries(&list)?;
                let formatted = entries
                    .iter()
                    .map(|entry| {
                        let id = string(&entry["id"], "Invalid spawn-entry identity.")?;
                        let species = string(&entry["species"], "Invalid spawn-entry species.")?;
                        Ok(format!("{id} {species} {}", entry["weight"]))
                    })
                    .collect::<QueryResult<Vec<_>>>()?;
                Ok(formatted.join(" "))
            }
            "membership" => {
                let id = species
                    .split_whitespace()
                    .next()
                    .ok_or_else(|| QueryError::invalid("Missing spawn-entry identity."))?;
                boolean(
                    spawn_entries(&geometry.spawn_list(self, pos)?)?
                        .iter()
                        .any(|entry| entry["id"] == id),
                )
            }
            "placement" => self.placement(geometry, pos, species),
            "gaussian_cache" => {
                if entity["gaussian_cache"] == "unknown" {
                    return Err(QueryError::missing(
                        "Entity.rand.nextGaussian.cache_unknown",
                    ));
                }
                Ok(string(&entity["gaussian_cache"], "Invalid Gaussian cache.")?.to_owned())
            }
            "gaussian_strict_multiplier" => match entity["strict_math"].as_str() {
                Some("pinned_jdk8u514") => Ok(strict::advanced_multiplier(species)),
                Some("pinned_jdk8") => Ok(strict::multiplier(species)),
                _ => Err(QueryError::missing(
                    "Entity.rand.nextGaussian.strict_math_policy_required",
                )),
            },
            "attribute_uuid" => uuid_owner(
                entity,
                "attribute_uuid",
                "fresh_follow_range_noninterference",
                "ThreadLocalRandom.AttributeModifier.UUID.policy_required",
            ),
            "initialization_facts" => initialization(&scene["initialization"][position_key(pos)]),
            "subclass_attribute_uuid" => uuid_owner(
                entity,
                "subclass_attribute_uuid",
                "fresh_distinct_attribute_maps",
                "ThreadLocalRandom.subclass_modifier_UUID.policy_required",
            ),
            "spawn_entity" => self.spawn_entity(pos, species),
            "entity_state" => self.entity_state(pos),
            "sky_light" | "neighbor_light" => {
                let light = geometry.lookup(self, "lighting", pos)?;
                let key = if boundary == "sky_light" {
                    "sky"
                } else if scene["thunder"] == true {
                    "neighbor_thunder_skylight10"
                } else {
                    "neighbor"
                };
                let value = bounded_integer(&light[key], 15).ok_or_else(|| {
                    QueryError::missing(format!("EntityMob.light.explicit_{key}_required"))
                })?;
                Ok(value.to_string())
            }
            "living_support" => {
                if geometry.block(self, offset_y(pos, -1)?)?["can_entity_spawn"] != true {
                    return Ok("false".into());
                }
                let support = geometry.lookup(self, "living_support", pos)?;
                if let Some(brightness) = unit_float(&support["light_brightness"])
                    .filter(|_| has_exact_fields(&support, &["light_brightness"]))
                {
                    return boolean(f64::from(brightness as f32) <= 0.5);
                }
                Err(QueryError::missing(
                    "EntityMob.path_weight.light_brightness_required",
                ))
            }
            "collision" | "collision_after_initialization" => {
                self.collision(pos, species, boundary)
            }
            _ => Err(QueryError::missing(format!(
                "unsupported_scene_query.{boundary}"
            ))),
        }
    }

    fn distance(&self, pos: Point) -> QueryResult<String> {
        let center = [center(pos[0]), pos[1] as f64, center(pos[2])];
        let distance = |position: &Value| -> QueryResult<f64> {
            let mut total = 0.0;
            for (i, value) in center.into_iter().enumerate() {
                let other = position[i]
                    .as_f64()
                    .ok_or_else(|| QueryError::invalid("Invalid player or spawn position."))?;
                total += (value - other).powf(2.0);
            }
            Ok(total)
        };
        for player in self.scene["players"].as_array().into_iter().flatten() {
            if player["spectator"] != true && distance(&player["position"])? < 576.0 {
                return Ok("false".into());
            }
        }
        boolean(distance(&self.scene["spawn"])? >= 576.0)
    }

    fn placement(
        &self,
        geometry: &mut impl Geometry,
        pos: Point,
        species: &str,
    ) -> QueryResult<String> {
        let kind = species
            .split_whitespace()
            .nth(1)
            .ok_or_else(|| QueryError::invalid("Missing spawn-entry species."))?;
        if matches!(kind, "Squid" | "Guardian") {
            return Err(QueryError::missing(
                "canCreatureTypeSpawnAtLocation.IN_WATER.material_unavailable",
            ));
        }
        if !GROUND_SPECIES.contains(&kind) {
            return Err(QueryError::missing(format!(
                "EntitySpawnPlacementRegistry.{kind}.unvalidated"
            )));
        }
        let below = geometry.block(self, offset_y(pos, -1)?)?;
        if below["top_solid"] != true || below["forbidden_support"] == true {
            return Ok("false".into());
        }
        for at in [pos, offset_y(pos, 1)?] {
            let block = geometry.block(self, at)?;
            if ["block_normal_cube", "power", "liquid", "rail"]
                .iter()
                .any(|&name| block[name] == true)
            {
                return Ok("false".into());
            }
        }
        Ok("true".into())
    }

    fn collision(&self, pos: Point, species: &str, boundary: &str) -> QueryResult<String> {
        let key = format!("{species}@{}", position_key(pos));
        let value = self.scene["collision"].get(&key).ok_or_else(|| {
            QueryError::missing(format!(
                "EntityLiving.isNotColliding.species_geometry_missing_{key}"
            ))
        })?;
        let value = if boundary == "collision_after_initialization" {
            value.get("after_initialization").ok_or_else(|| {
                QueryError::missing("EntityLiving.post_initialization_collision.explicit_required")
            })?
        } else {
            value
        };
        const KEYS: [&str; 4] = [
            "liquid",
            "block_boxes",
            "entity_clear",
            "after_initialization",
        ];
        let (Some(fields), Some(liquid), Some(block_boxes), Some(clear)) = (
            value.as_object(),
            value["liquid"].as_bool(),
            value["block_boxes"].as_u64(),
            value["entity_clear"].as_bool(),
        ) else {
            return Err(QueryError::missing(
                "EntityLiving.isNotColliding.explicit_inputs_required",
            ));
        };
        if fields.keys().any(|name| !KEYS.contains(&name.as_str())) {
            return Err(QueryError::missing(
                "EntityLiving.isNotColliding.explicit_inputs_required",
            ));
        }
        boolean(!liquid && block_boxes == 0 && clear)
    }

    fn entity_state(&mut self, pos: Point) -> QueryResult<String> {
        let policy = &self.scene["entity_policy"];
        let state = policy["states"].get(self.ordinal).and_then(Value::as_str);
        if let Some(state) = state.filter(|_| policy["assignment"] != "unavailable") {
            self.construct_position = Some(pos);
            self.ordinal += 1;
            return Ok(state.to_owned());
        }
        Err(QueryError::missing(format!(
            "Entity.rand.constructor_assignment.unavailable_ordinal_{}",
            self.ordinal
        )))
    }

    fn spawn_entity(&mut self, pos: Point, species: &str) -> QueryResult<String> {
        let policy = &self.scene["insertion_policy"];
        if !has_exact_fields(
            policy,
            &[
                "existing_uuids",
                "unloaded_uuids",
                "callbacks",
                "entity_ids",
            ],
        ) {
            return Err(QueryError::missing(
                "World.spawnEntity.explicit_registry_and_callbacks_required",
            ));
        }
        if policy["callbacks"] != "vanilla_tracker_only_unticked"
            || policy["entity_ids"] != "fresh_unique"
        {
            return Err(QueryError::missing(
                "World.onEntityAdded.unsupported_callback_or_entity_id_policy",
            ));
        }
        let existing = uuid_registry(&policy["existing_uuids"])?;
        let unloaded = uuid_registry(&policy["unloaded_uuids"])?;
        if !unloaded.is_subset(&existing) {
            return Err(QueryError::invalid(
                "Unloaded UUIDs must be in the existing registry.",
            ));
        }
        let states = self.scene["entity_policy"]["states"]
            .as_array()
            .ok_or_else(|| QueryError::invalid("Missing constructor RNG states."))?;
        let ordinal = self.ordinal.checked_sub(1);
        let state = match ordinal {
            Some(index) => states.get(index),
            None => states.last(),
        }
        .and_then(Value::as_str)
        .and_then(|raw| raw.parse().ok())
        .ok_or_else(|| QueryError::invalid("Missing constructor RNG state for insertion."))?;
        let uuid = entity_uuid(state);
        if existing.contains(uuid.as_str()) || self.added_uuids.contains(&uuid) {
            if unloaded.contains(uuid.as_str()) {
                return Err(QueryError::missing(
                    "WorldServer.canAddEntity.unloaded_duplicate_removal_unvalidated",
                ));
            }
            return Ok("false".into());
        }
        let chunk = chunk_at(pos);
        if !self.loaded.contains(&chunk) {
            return Ok("false".into());
        }
        self.added_uuids.insert(uuid.clone());
        let variant = ordinal
            .and_then(|ordinal| self.variants.get(&ordinal))
            .unwrap_or(&Value::Null);
        let (half, height) = body_dimensions(species, variant)?;
        let [x, _, z] = self.construct_position.unwrap_or(pos);
        let [x, z] = [center(x), center(z)];
        let y = pos[1];
        let section = y.div_euclid(16).clamp(0, 15);
        self.inserted.push(json!({"uuid":uuid,"species":species,"position":[json!(x),json!(y),json!(z)],
            "chunk":chunk,"section":section,"box":[json!(x-half),json!(y),json!(z-half),json!(x+half),json!(y as f64+height),json!(z+half)]}));
        Ok("true".into())
    }
}

fn fixed_integers<const N: usize>(value: &Value) -> Option<[i64; N]> {
    let values = value.as_array()?;
    if values.len() != N {
        return None;
    }
    let mut result = [0; N];
    for (output, value) in result.iter_mut().zip(values) {
        *output = value.as_i64()?;
    }
    Some(result)
}

pub fn point(value: &Value) -> QueryResult<Point> {
    fixed_integers(value).ok_or_else(|| QueryError::invalid("Invalid scene query position."))
}

pub fn center(block: i64) -> f64 {
    f64::from(block as f32 + 0.5_f32)
}

fn position_key([x, y, z]: Point) -> String {
    format!("{x},{y},{z}")
}

fn chunk_key([x, z]: [i64; 2]) -> String {
    format!("{x},{z}")
}

fn chunk_at([x, _, z]: Point) -> [i64; 2] {
    [x.div_euclid(16), z.div_euclid(16)]
}

fn offset_y(mut pos: Point, delta: i64) -> QueryResult<Point> {
    pos[1] = pos[1]
        .checked_add(delta)
        .ok_or_else(|| QueryError::invalid("Invalid scene query position."))?;
    Ok(pos)
}

fn has_exact_fields(value: &Value, keys: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|map| map.len() == keys.len() && keys.iter().all(|key| map.contains_key(*key)))
}

fn string<'a>(value: &'a Value, message: &str) -> QueryResult<&'a str> {
    value.as_str().ok_or_else(|| QueryError::invalid(message))
}

fn boolean(value: bool) -> QueryResult<String> {
    Ok(value.to_string())
}

fn spawn_entries(value: &Value) -> QueryResult<&[Value]> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| QueryError::invalid("Invalid spawn-list entries."))
}

fn bounded_integer(value: &Value, max: u64) -> Option<u64> {
    value.as_u64().filter(|&n| n <= max)
}

fn unit_float(value: &Value) -> Option<f64> {
    value.as_f64().filter(|n| (0.0..=1.0).contains(n))
}

fn initialization(value: &Value) -> QueryResult<String> {
    let (Some(difficulty), Some(halloween)) = (
        unit_float(&value["clamped_additional_difficulty"]),
        value["halloween"].as_bool(),
    ) else {
        return Err(QueryError::missing(
            "initialization.explicit_clamped_difficulty_and_calendar_required",
        ));
    };
    if !has_exact_fields(value, &["clamped_additional_difficulty", "halloween"]) {
        return Err(QueryError::missing(
            "initialization.explicit_clamped_difficulty_and_calendar_required",
        ));
    }
    Ok(format!("{:08x} {halloween}", (difficulty as f32).to_bits()))
}

fn uuid_owner(entity: &Value, key: &str, policy: &str, missing: &str) -> QueryResult<String> {
    if entity[key] != policy {
        return Err(QueryError::missing(missing));
    }
    Ok("separate_owner_noninterference".into())
}

fn uuid_registry(value: &Value) -> QueryResult<BTreeSet<&str>> {
    let entries = value
        .as_array()
        .filter(|entries| entries.len() <= 100_000)
        .ok_or_else(|| QueryError::invalid(REGISTRY_ERROR))?;
    let mut registry = BTreeSet::new();
    for item in entries {
        let uuid = item
            .as_str()
            .filter(|entry| UUID.is_match(entry))
            .ok_or_else(|| QueryError::invalid(REGISTRY_ERROR))?;
        if !registry.insert(uuid) {
            return Err(QueryError::invalid(REGISTRY_ERROR));
        }
    }
    Ok(registry)
}

fn body_dimensions(species: &str, variant: &Value) -> QueryResult<(f64, f64)> {
    let (width, height) = match species {
        "Witch" | "Zombie" => (0.6_f32, 1.95_f32),
        "Creeper" => (0.6, 1.7),
        "Skeleton" => (0.6, 1.99),
        "Spider" => (1.4, 0.9),
        "Slime" => {
            let size = variant["slime_size"]
                .as_f64()
                .or_else(|| (variant["slime_size"] == true).then_some(1.0));
            let size = size
                .filter(|size| [1., 2., 4.].contains(size))
                .ok_or_else(|| QueryError::missing("Slime.initialized_size_required"))?;
            let height = 0.51000005_f32 * size as f32;
            (height, height)
        }
        _ => return Err(QueryError::invalid(format!("'{species}'"))),
    };
    let scale = if variant["child"] == true { 0.5 } else { 1.0 };
    Ok((f64::from(width) * scale / 2.0, f64::from(height) * scale))
}

pub fn entity_uuid(state: u64) -> String {
    let mut random = JavaRandom(state);
    let mut long = || {
        let high = i64::from(random.next_int_unbounded()) << 32;
        high.wrapping_add(i64::from(random.next_int_unbounded())) as u64
    };
    let most = (long() & 0xffff_ffff_ffff_0fff) | 0x4000;
    let least = (long() & 0x3fff_ffff_ffff_ffff) | 0x8000_0000_0000_0000;
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        most >> 32,
        (most >> 16) & 0xffff,
        most & 0xffff,
        least >> 48,
        least & 0xffff_ffff_ffff
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(solid: bool) -> Value {
        json!({"normal_cube":solid,"block_normal_cube":solid,"power":false,"liquid":false,
               "rail":false,"top_solid":solid,"forbidden_support":false,"can_entity_spawn":solid})
    }

    fn scene() -> Value {
        json!({
            "chunk_policy":{"loaded_and_sent":[[-1,0],[0,0]]},
            "population":{"0,0":true,"-1,0":false}, "border":[-8,-16,16,16],
            "category":{"flags":[true,false,false],"counted_chunks":289,"initial_monsters":70},
            "columns":{"1,2":256,"2,2":true},
            "blocks":{"1,63,2":block(true),"1,64,2":block(false),"1,65,2":block(false)},
            "huts":[{"box":[1,64,2,1,64,2],"list_id":"hut"}],
            "biomes":{"2,64,2":"plains"},
            "species_lists":{"hut":[{"id":"witch","species":"Witch","weight":1}],
                             "plains":[{"id":"z","species":"Zombie","weight":10}]},
            "spawn":[100,64,100], "players":[{"position":[1.5,64,2.5],"spectator":true}],
            "thunder":true, "lighting":{"1,64,2":{"sky":0,"neighbor":8}},
            "living_support":{"1,64,2":{"light_brightness":0.50000001}},
            "collision":{"Witch@1,64,2":{"liquid":false,"block_boxes":0,"entity_clear":true,
                "after_initialization":{"liquid":false,"block_boxes":1,"entity_clear":true}}},
            "initialization":{"1,64,2":{"clamped_additional_difficulty":0.7,"halloween":false}},
            "entity_policy":{"assignment":"declared_constructor_states","states":["1","1"],
                "gaussian_cache":"unknown","attribute_uuid":"fresh_follow_range_noninterference"},
            "insertion_policy":{"existing_uuids":[],"unloaded_uuids":[],
                "callbacks":"vanilla_tracker_only_unticked","entity_ids":"fresh_unique"}
        })
    }

    fn query(boundary: &str, pos: Point, species: &str) -> Value {
        json!({"boundary":boundary,"position":pos,"species":species})
    }

    #[test]
    fn matches_explicit_geometry_and_missing_boundaries() {
        let mut queries = Queries::new(&scene());
        for (boundary, pos, species, expected) in [
            ("category", [99, 0, 99], "", "open"),
            ("placement", [16, 64, 2], "witch Witch", "false"),
            (
                "placement",
                [-1, 64, 2],
                "witch Witch",
                "unavailable:world_query.requires_loaded_populated_chunk_(-1, 0)",
            ),
            ("placement", [1, 64, 2], "witch Witch", "true"),
            (
                "placement",
                [1, 64, 2],
                "fish Squid",
                "unavailable:canCreatureTypeSpawnAtLocation.IN_WATER.material_unavailable",
            ),
            (
                "placement",
                [1, 64, 2],
                "fish Cod",
                "unavailable:EntitySpawnPlacementRegistry.Cod.unvalidated",
            ),
            ("column_height", [1, 0, 2], "", "256"),
            (
                "column_height",
                [3, 0, 2],
                "",
                "unavailable:populated_column_height.missing_at_3,2",
            ),
            ("normal_cube", [1, 63, 2], "", "true"),
            ("species_list", [1, 64, 2], "", "witch Witch 1"),
            ("species_list", [2, 64, 2], "", "z Zombie 10"),
            ("membership", [2, 64, 2], "witch Witch", "false"),
            ("distance", [1, 64, 2], "", "true"),
            ("sky_light", [1, 64, 2], "Witch", "0"),
            (
                "neighbor_light",
                [1, 64, 2],
                "Witch",
                "unavailable:EntityMob.light.explicit_neighbor_thunder_skylight10_required",
            ),
            ("living_support", [1, 64, 2], "Witch", "true"),
            ("collision", [1, 64, 2], "Witch", "true"),
            (
                "collision_after_initialization",
                [1, 64, 2],
                "Witch",
                "false",
            ),
            (
                "initialization_facts",
                [1, 64, 2],
                "Witch",
                "3f333333 false",
            ),
            (
                "attribute_uuid",
                [999, 0, 999],
                "",
                "separate_owner_noninterference",
            ),
            (
                "gaussian_cache",
                [999, 0, 999],
                "",
                "unavailable:Entity.rand.nextGaussian.cache_unknown",
            ),
            (
                "gaussian_strict_multiplier",
                [0, 0, 0],
                "3ff0000000000000",
                "unavailable:Entity.rand.nextGaussian.strict_math_policy_required",
            ),
        ] {
            assert_eq!(
                queries.answer(&query(boundary, pos, species)).unwrap(),
                expected,
                "{boundary}"
            );
        }
        assert_eq!(
            queries
                .answer(&query("column_height", [2, 0, 2], ""))
                .unwrap_err()
                .to_string(),
            "Column height must be0..256."
        );
        queries.scene["blocks"]["1,63,2"]["forbidden_support"] = json!(true);
        assert_eq!(
            queries
                .answer(&query("placement", [1, 64, 2], "witch Witch"))
                .unwrap(),
            "false"
        );
        queries.scene["players"][0]["spectator"] = json!(false);
        queries.scene["players"][0]["position"] = json!([25.5, 64, 2.5]);
        assert_eq!(
            queries.answer(&query("distance", [1, 64, 2], "")).unwrap(),
            "true"
        );
        queries.scene["players"][0]["position"][0] = json!(25.49);
        assert_eq!(
            queries.answer(&query("distance", [1, 64, 2], "")).unwrap(),
            "false"
        );
    }

    #[test]
    fn matches_uuid_and_insertion_bookkeeping() {
        for (state, expected) in [
            (0, "00000000-0040-442d-8aa8-544e2d3873c4"),
            (1, "0005deeb-bb61-488d-9f41-11596023eaf1"),
            ((1 << 48) - 1, "fffa2113-451f-4fcd-b60f-9742fa4cfc98"),
            (25214903917, "bb20b45f-d4d9-4138-bd93-cb799b3970be"),
        ] {
            assert_eq!(entity_uuid(state), expected);
        }
        let mut queries = Queries::new(&scene());
        let construct = query("entity_state", [1, 70, 2], "Witch");
        let spawn = query("spawn_entity", [3, 64, 4], "Witch");
        assert_eq!(queries.answer(&construct).unwrap(), "1");
        queries.subclass(&json!({"ordinal":0,"child":true}));
        assert_eq!(queries.answer(&spawn).unwrap(), "true");
        assert_eq!(
            queries.inserted,
            [json!({
                "uuid":"0005deeb-bb61-488d-9f41-11596023eaf1", "species":"Witch",
                "position":[1.5,64,2.5], "chunk":[0,0], "section":4,
                "box":[1.3499999940395355,64,2.3499999940395355,1.6500000059604645,64.97500002384186,2.6500000059604645]
            })]
        );
        assert_eq!(queries.answer(&construct).unwrap(), "1");
        assert_eq!(queries.answer(&spawn).unwrap(), "false");
        assert_eq!(
            queries.answer(&construct).unwrap(),
            "unavailable:Entity.rand.constructor_assignment.unavailable_ordinal_2"
        );

        let mut queries = Queries::new(&scene());
        let uuid = entity_uuid(1);
        queries.scene["insertion_policy"]["existing_uuids"] = json!([uuid]);
        queries.scene["insertion_policy"]["unloaded_uuids"] = json!([uuid]);
        assert_eq!(queries.answer(&construct).unwrap(), "1");
        assert_eq!(
            queries.answer(&spawn).unwrap(),
            "unavailable:WorldServer.canAddEntity.unloaded_duplicate_removal_unvalidated"
        );
        queries.scene["insertion_policy"]["unloaded_uuids"] = json!([entity_uuid(2)]);
        assert_eq!(
            queries.answer(&spawn).unwrap_err().to_string(),
            "Unloaded UUIDs must be in the existing registry."
        );
    }

    #[test]
    fn geometry_hooks_reuse_base_policy_and_support_overrides() {
        struct TestGeometry;
        impl Geometry for TestGeometry {
            fn lookup(&mut self, state: &Queries, name: &str, pos: Point) -> QueryResult<Value> {
                if name == "biomes" {
                    return Ok(json!("plains"));
                }
                state.lookup(name, pos)
            }
            fn block(&mut self, _state: &Queries, pos: Point) -> QueryResult<Value> {
                Ok(block(pos[1] == 63))
            }
            fn before_answer(
                &mut self,
                state: &mut Queries,
                query: &Value,
            ) -> QueryResult<Option<String>> {
                if query["boundary"] == "column_height" {
                    let [x, _, z] = point(&query["position"])?;
                    state.scene["columns"][format!("{x},{z}")] = json!(64);
                }
                Ok(None)
            }
        }
        let mut queries = Queries::new(&scene());
        let mut geometry = TestGeometry;
        for (boundary, pos, species, expected) in [
            ("column_height", [7, 0, 7], "", "64"),
            (
                "column_height",
                [-1, 0, 0],
                "",
                "unavailable:world_query.requires_loaded_populated_chunk_(-1, 0)",
            ),
            ("species_list", [7, 64, 7], "", "z Zombie 10"),
            ("placement", [7, 64, 7], "witch Witch", "true"),
        ] {
            assert_eq!(
                queries
                    .answer_with(&query(boundary, pos, species), &mut geometry)
                    .unwrap(),
                expected
            );
        }
    }
}
