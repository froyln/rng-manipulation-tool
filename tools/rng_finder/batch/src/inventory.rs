//! Java base generation. Never present this as populated-world evidence.
use super::*;
use regex::Regex;
use std::collections::{BTreeMap, HashSet};

type Column = (i32, i32, i32);

struct Inventory {
    materials: BTreeMap<i32, i64>,
    records: Vec<([i32; 3], Value)>,
}

fn take<const N: usize>(raw: &mut &[u8]) -> Result<[u8; N]> {
    let (head, rest) = raw
        .split_first_chunk::<N>()
        .ok_or("Generated inventory incomplete: truncated record.")?;
    *raw = rest;
    Ok(*head)
}
fn int(raw: &mut &[u8]) -> Result<i32> {
    Ok(i32::from_be_bytes(take(raw)?))
}

fn decode(mut raw: &[u8], columns: &[Column]) -> Result<Inventory> {
    if raw.len() > 64 * 1024 * 1024 {
        return Err("Generated inventory incomplete: binary cap.".into());
    }
    if int(&mut raw)? != 1 {
        return Err("Unknown generated inventory protocol.".into());
    }
    let mut materials = BTreeMap::<i32, i64>::new();
    let mut records = vec![];
    let mut seen = HashSet::new();
    for &(cx, limit, cz) in columns {
        if (int(&mut raw)?, int(&mut raw)?, int(&mut raw)?) != (cx, cz, limit) {
            return Err("Generated inventory footprint mismatch.".into());
        }
        let count = int(&mut raw)?;
        if !(0..=65536).contains(&count) {
            return Err("Generated inventory incomplete: material count cap.".into());
        }
        let mut states = HashSet::new();
        let mut total = 0_i64;
        for _ in 0..count {
            let state = int(&mut raw)?;
            let n = int(&mut raw)?;
            if !(1..=65535).contains(&state) || n <= 0 || !states.insert(state) {
                return Err("Generated inventory incomplete: invalid material record.".into());
            }
            total += i64::from(n);
            *materials.entry(state).or_default() += i64::from(n);
        }
        if total > 256 * i64::from(limit) {
            return Err("Generated inventory incomplete: material volume exceeded.".into());
        }
        let count = int(&mut raw)?;
        if count < 0 || count as usize + records.len() > 100_000 {
            return Err("Generated inventory incomplete: direct record cap.".into());
        }
        for _ in 0..count {
            let pos = [int(&mut raw)?, int(&mut raw)?, int(&mut raw)?];
            let state = int(&mut raw)?;
            let [tick] = take(&mut raw)?;
            let len = usize::from(u16::from_be_bytes(take(&mut raw)?));
            if len > 4096 || len > raw.len() {
                return Err("Generated inventory incomplete: description cap/truncation.".into());
            }
            let (text, rest) = raw.split_at(len);
            raw = rest;
            if !text.is_ascii() {
                return Err("Invalid material description".into());
            }
            if pos[0].div_euclid(16) != cx
                || pos[2].div_euclid(16) != cz
                || !(0..limit).contains(&pos[1])
                || !seen.insert(pos)
                || !states.contains(&state)
                || tick != 1
            {
                return Err("Generated inventory record outside footprint.".into());
            }
            records.push((
                pos,
                json!({"position":pos,"legacy_state":state,"block_id":state/16,
                "metadata":state%16,"tick_randomly":true,"state":std::str::from_utf8(text)?}),
            ));
        }
    }
    if !raw.is_empty() {
        return Err("Trailing generated inventory data.".into());
    }
    Ok(Inventory { materials, records })
}

pub fn runtime() -> Result<String> {
    let cp = rng_java_runtime::classpath()?;
    let jar = std::env::split_paths(&cp)
        .next()
        .ok_or("Missing Minecraft runtime")?;
    Ok(format!("{:x}", Sha256::digest(fs::read(jar)?)))
}

pub fn profile(digest: &str) -> &'static str {
    if digest == "7759cd230d653a03afa13dbd9e45eabf635c4720465439ffc3b9151192c2e8c6" {
        "historical-7759"
    } else {
        "standalone-local-mcp"
    }
}

fn identity(scanner: &rng_terrain::Scanner) -> Result<(String, &'static str)> {
    if let Some(registered) = scanner.registered_profile(false)? {
        return Ok((
            registered
                .runtime_sha256
                .ok_or("Missing generated runtime digest")?,
            registered.id,
        ));
    }
    let digest = runtime()?;
    Ok((digest.clone(), profile(&digest)))
}

pub fn annotate(
    scanner: &mut rng_terrain::Scanner,
    mode: &str,
    seed: i64,
    plan: &str,
) -> Result<(usize, String)> {
    let columns = rng_world::ticking_footprint(mode, plan)?;
    let before = identity(scanner)?;
    let inventory = decode(&scanner.inventory(seed, &columns)?, &columns)?;
    if identity(scanner)? != before {
        return Err(
            "Generated cleanup runtime identity changed; inspect and register it before use."
                .into(),
        );
    }
    let (digest, profile) = before;
    let corner = Regex::new(r"Combined schematic minimum corner: (-?\d+), (-?\d+), (-?\d+)")?
        .captures(plan)
        .ok_or("Missing schematic origin")?;
    let size = Regex::new(r"Combined dimensions: (\d+) x (\d+) x (\d+)")?
        .captures(plan)
        .ok_or("Missing schematic size")?;
    let mut limits = [0..0, 0..0, 0..0];
    for (i, limit) in limits.iter_mut().enumerate() {
        let start = corner[i + 1].parse::<i32>()?;
        let end = start
            .checked_add(size[i + 1].parse::<i32>()?)
            .ok_or("Schematic bounds overflow")?;
        *limit = start..end;
    }
    let mut protected = vec![];
    let mut removals = vec![];
    for (pos, record) in inventory.records {
        if (0..3).all(|i| limits[i].contains(&pos[i])) {
            protected.push(record)
        } else {
            removals.push(record)
        }
    }
    let counts = |fluid: bool| {
        inventory
            .materials
            .iter()
            .filter(|(k, _)| !fluid || (8..=11).contains(&(**k / 16)))
            .map(|(k, v)| format!(r#""{k}":{v}"#))
            .collect::<Vec<_>>()
            .join(",")
    };
    let footprint: Vec<_> = columns
        .iter()
        .map(|&(x, y, z)| json!({"chunk":[x,z],"y_min":0,"y_max_exclusive":y}))
        .collect();
    let mut metadata = json!({
        "schema":"generated-cleanup-v1","mode":if mode=="Gold"{"Overworld Pigman"}else{"Iron"},
        "seed":seed.to_string(),"domain":protocol::domain(),"runtime_sha256":digest,"runtime_profile_id":profile,
        "source_symbols":["ChunkGeneratorOverworld.generateChunk","Block.getTickRandomly","WorldServer.updateBlocks","BlockPortal.updateTick","Village.tick"],
        "rng_boundary":"Native generator RNG only; World.rand state, updateLCG and random-tick outcomes are not reconstructed.",
        "inventory_policy":"Conservative potential random-tick consumers; the tick flag alone does not prove a World.rand draw.",
        "complete":false,"readiness":"incomplete; population and history unknown","footprint":footprint,
        "generated_material_counts":{},"direct_random_tick_removals":removals,"protected_build_exclusions":protected,
        "secondary_fluid_coordinates":"not enumerated; use material counts and inspect fluid supplies",
        "secondary_fluid_material_counts":{},
        "unknown_operations":["Populate/decorate every footprint chunk; cross-boundary feature and structure writes are unmodeled, with no proved finite halo.",
            "Inspect existing edits, growth, scheduled ticks, fluid supply, weather, entities and tile consumers.",
            "Resolve protected build overlaps without changing machinery, villager/door/support geometry, lighting, heightmaps or collision.",
            "Verify the actual loaded/ticking set, order and post-reset phase before village or portal tick."]
    });
    // Python sorts the integer material IDs numerically before serializing JSON keys.
    let mut encoded = String::from("{");
    metadata.sort_all_objects();
    for (i, (key, value)) in metadata.as_object().unwrap().iter().enumerate() {
        if i > 0 {
            encoded.push(',')
        }
        encoded.push_str(&format!(r#""{key}":"#));
        match key.as_str() {
            "generated_material_counts" | "secondary_fluid_material_counts" => {
                encoded.push('{');
                encoded.push_str(&counts(key.starts_with("secondary")));
                encoded.push('}');
            }
            _ => encoded.push_str(&value.to_string()),
        }
    }
    encoded.push('}');
    let report=format!(concat!(
        "Generated cleanup: INCOMPLETE — predicted default Java 1.12.2 Overworld blocks, not a populated or existing-world inventory.\n",
        "Predicted random-tick removal positions: {}; protected build overlaps: {}. Secondary fluid coordinates were not enumerated; known generated fluid material counts are included in the inventory.\n",
        "Remove listed growth/fire/decay consumers or replace with inert blocks only after checking light, collision, fluid and support effects. Preserve all build geometry and villagers.\n",
        "Decoration and history are unknown across the entire listed footprint. Inspect a saved copy for actual blocks; saved blocks do not prove future RNG consumers absent. No world is edited.\n",
        "This inventory does not establish normal-world operation or replace the calculator’s controlled-world prerequisites.\n",
        "Generated cleanup inventory JSON:\n{}\n\n"),removals.len(),protected.len(),encoded);
    Ok((columns.len(), report))
}

/// Check a disposable generated column through the same JVM and decoder as a search.
pub(super) fn probe() -> Result<String> {
    let runtime_before = runtime()?;
    let columns = [(-1, 1, 0)];
    let bytes = rng_terrain::Scanner::default().inventory(0, &columns)?;
    let result = decode(&bytes, &columns)?;
    if result.materials.values().sum::<i64>() != 256 {
        return Err("Generated inventory did not return a complete bedrock layer.".into());
    }
    if runtime()? != runtime_before {
        return Err("Generated runtime changed during preflight.".into());
    }
    Ok(format!(
        "ready ({}; base generation only)",
        profile(&runtime_before)
    ))
}
