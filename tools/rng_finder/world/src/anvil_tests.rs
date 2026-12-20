use super::*;
use crate::{census_report, saved_census, TickFlagMapping};
use flate2::write::{GzEncoder, ZlibEncoder};
use flate2::Compression;
use serde_json::json;
use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use tempfile::TempDir;
use valence_nbt::compound;

fn encode(root: &Compound) -> Vec<u8> {
    let mut raw = Vec::new();
    valence_nbt::to_binary(root, &mut raw, "").unwrap();
    raw
}

fn compress(raw: &[u8], codec: u8) -> Vec<u8> {
    if codec == 1 {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(raw).unwrap();
        encoder.finish().unwrap()
    } else {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(raw).unwrap();
        encoder.finish().unwrap()
    }
}

fn save() -> TempDir {
    let save = tempfile::tempdir().unwrap();
    fs::create_dir(save.path().join("region")).unwrap();
    let level = compound! {
        "Data" => compound! {
            "DataVersion" => 1343_i32,
            "RandomSeed" => -42_i64,
            "Time" => 123_i64,
            "generatorName" => "default",
            "GameRules" => compound! { "randomTickSpeed" => "3" },
        },
    };
    fs::write(save.path().join("level.dat"), compress(&encode(&level), 1)).unwrap();
    save
}

fn chunk(cx: i32, cz: i32, sections: Vec<Compound>) -> Compound {
    compound! {
        "Level" => compound! {
            "xPos" => cx,
            "zPos" => cz,
            "TerrainPopulated" => 1_i8,
            "Sections" => List::Compound(sections),
            "Entities" => List::End,
            "TileEntities" => List::Compound(vec![compound! { "Text" => "\0🌲" }]),
        },
    }
}

fn section(y: i8) -> Compound {
    let mut blocks = vec![0_i8; 4096];
    blocks[254] = 14;
    blocks[255] = 254_u8 as i8;
    let mut data = vec![0_i8; 2048];
    data[127] = 0x9b_u8 as i8;
    let mut add = vec![0_i8; 2048];
    add[127] = 0xf2_u8 as i8;
    compound! {
        "Y" => y,
        "Blocks" => Value::ByteArray(blocks),
        "Data" => Value::ByteArray(data),
        "Add" => Value::ByteArray(add),
    }
}

fn append(region: &mut Vec<u8>, cx: i32, cz: i32, codec: u8, payload: &[u8]) {
    let offset = region.len() / SECTOR_BYTES;
    let sectors = (payload.len() + 5).div_ceil(SECTOR_BYTES);
    let index = (cx.rem_euclid(32) + 32 * cz.rem_euclid(32)) as usize * 4;
    let location = ((offset << 8) | sectors) as u32;
    region[index..index + 4].copy_from_slice(&location.to_be_bytes());
    region.extend_from_slice(&((payload.len() + 1) as u32).to_be_bytes());
    region.push(codec);
    region.extend_from_slice(payload);
    region.resize((offset + sectors) * SECTOR_BYTES, 0);
}

fn region_with_chunk(cx: i32, cz: i32, codec: u8, root: &Compound) -> Vec<u8> {
    let mut region = vec![0; 2 * SECTOR_BYTES];
    append(&mut region, cx, cz, codec, &compress(&encode(root), codec));
    region
}

fn expect_error<T>(result: Result<T>, message: &str) {
    let error = result.err().expect("invalid fixture accepted").to_string();
    assert!(
        error.contains(message),
        "expected {message:?}, got {error:?}"
    );
}

#[test]
fn reads_negative_coordinates_metadata_and_cached_sectors() {
    let save = save();
    let region_name = Path::new("region").join("r.-2.-1.mca");
    let path = save.path().join(&region_name);
    let mut bytes = region_with_chunk(-33, -1, 1, &chunk(-33, -1, vec![section(1)]));
    append(
        &mut bytes,
        -34,
        -1,
        2,
        &compress(&encode(&chunk(-34, -1, vec![section(15)])), 2),
    );
    fs::write(&path, &bytes).unwrap();

    let mut world = SavedWorld::open_with_chunk_limit(save.path(), 2).unwrap();
    assert_eq!(world.path(), dunce::canonicalize(save.path()).unwrap());
    assert_eq!(
        (world.seed(), world.time(), world.max_chunks()),
        (-42, 123, 2)
    );
    assert_eq!(
        world.settings()["generatorName"],
        Value::String("default".into())
    );
    assert_eq!(world.block(-513, 16, -1).unwrap(), (0xffe, 9));
    assert_eq!(world.block(-514, 16, -1).unwrap(), (0x20e, 11));
    assert_eq!(world.block(-513, 32, -1).unwrap(), (0, 0));
    assert_eq!(world.block(0, -1, 0).unwrap(), (0, 0));
    assert_eq!(world.block(0, 256, 0).unwrap(), (0, 0));
    assert_eq!(fs::read(&path).unwrap(), bytes);

    // Changing the file after its first read must not change the source bytes
    // that later chunks in the same snapshot are decoded from.
    fs::write(&path, []).unwrap();
    assert_eq!(world.block(-529, 240, -1).unwrap(), (0xffe, 9));
    let chunk = world.chunk(-33, -1).unwrap();
    assert_eq!(chunk.sections()[&1].blocks().nth(255), Some((0xffe, 9)));
    assert_eq!(
        chunk.metadata(),
        &ChunkMetadata {
            terrain_populated: true,
            tile_ticks: None,
            entities: Some(0),
            tile_entities: Some(1),
        }
    );
    assert_eq!(
        world
            .inspected_chunks()
            .map(|(pos, _)| pos)
            .collect::<Vec<_>>(),
        [(-34, -1), (-33, -1)]
    );
    assert_eq!(
        world.snapshot_hashes()[region_name.to_str().unwrap()],
        digest(&bytes)
    );
    assert_eq!(
        world.snapshot_hashes()["level.dat"],
        digest(&fs::read(save.path().join("level.dat")).unwrap())
    );
    expect_error(world.chunk(-35, -1), "chunk cap reached");
}

#[test]
fn reports_unsaved_slots_and_bad_region_headers() {
    let save = save();
    let mut world = SavedWorld::open(save.path()).unwrap();
    expect_error(world.chunk(0, 0), "chunk (0, 0) has not been saved");
    let path = save.path().join("region/r.0.0.mca");
    fs::write(&path, [0; 16]).unwrap();
    expect_error(world.chunk(0, 0), "Invalid Anvil region header");
    let bytes = region_with_chunk(1, 0, 2, &chunk(1, 0, vec![]));
    fs::write(path, bytes).unwrap();
    let mut world = SavedWorld::open_with_chunk_limit(save.path(), 1).unwrap();
    expect_error(world.chunk(0, 0), "chunk (0, 0) has not been saved");
    assert!(world.chunk(1, 0).unwrap().sections().is_empty());
}

#[test]
fn rejects_bad_locations_lengths_and_compression() {
    let root = chunk(0, 0, vec![]);
    let original = region_with_chunk(0, 0, 2, &root);
    for location in [0x101_u32, 0x301, 0xffffff01] {
        let mut bytes = original.clone();
        bytes[..4].copy_from_slice(&location.to_be_bytes());
        expect_error(read_chunk(&bytes, 0, 0), "Invalid Anvil chunk location");
    }
    for size in [0_u32, 1, SECTOR_BYTES as u32 - 3, u32::MAX] {
        let mut bytes = original.clone();
        bytes[2 * SECTOR_BYTES..2 * SECTOR_BYTES + 4].copy_from_slice(&size.to_be_bytes());
        expect_error(read_chunk(&bytes, 0, 0), "Invalid Anvil chunk length");
    }
    let mut bytes = original;
    bytes[2 * SECTOR_BYTES + 4] = 3;
    expect_error(
        read_chunk(&bytes, 0, 0),
        "Unsupported 1.12 Anvil compression 3",
    );
}

#[test]
fn rejects_bad_chunk_nbt() {
    let cases = [
        (Compound::new(), "missing Level compound"),
        (chunk(1, 0, vec![]), "coordinates do not match"),
        (chunk(0, 0, vec![section(-1)]), "Invalid or duplicate"),
        (
            chunk(0, 0, vec![section(1), section(1)]),
            "Invalid or duplicate",
        ),
    ];
    for (root, error) in cases {
        expect_error(read_chunk(&region_with_chunk(0, 0, 2, &root), 0, 0), error);
    }
    for field in ["Blocks", "Data", "Add"] {
        let mut invalid = section(0);
        invalid.insert(field, Value::ByteArray(vec![0]));
        let bytes = region_with_chunk(0, 0, 2, &chunk(0, 0, vec![invalid]));
        expect_error(read_chunk(&bytes, 0, 0), "1.12 chunk section");
    }
}

#[test]
fn enforces_decompression_budget_and_single_complete_stream() {
    let mut root = chunk(0, 0, vec![]);
    root.insert("Padding", Value::ByteArray(Vec::new()));
    let padding = CHUNK_LIMIT - encode(&root).len();
    root.insert("Padding", Value::ByteArray(vec![0; padding]));
    let raw = encode(&root);
    assert_eq!(raw.len(), CHUNK_LIMIT);
    for codec in [1, 2] {
        let bytes = region_with_chunk(0, 0, codec, &root);
        assert!(read_chunk(&bytes, 0, 0).is_ok());
        let payload = compress(&raw, codec);
        let mut trailing = payload.clone();
        trailing.push(0);
        for payload in [
            payload[..payload.len() - 1].to_vec(),
            trailing,
            compress(&vec![0; CHUNK_LIMIT + 1], codec),
        ] {
            let mut bytes = vec![0; 2 * SECTOR_BYTES];
            append(&mut bytes, 0, 0, codec, &payload);
            expect_error(read_chunk(&bytes, 0, 0), "compressed");
        }
    }
}

#[test]
fn enforces_region_file_aggregate_and_count_budgets() {
    let save = save();
    let region = save.path().join("region");
    let first = region.join("r.0.0.mca");
    File::create(&first)
        .unwrap()
        .set_len(REGION_LIMIT as u64 + 1)
        .unwrap();
    let mut world = SavedWorld::open(save.path()).unwrap();
    expect_error(world.chunk(0, 0), REGION_BUDGET);

    let bytes = region_with_chunk(0, 0, 2, &chunk(0, 0, vec![]));
    fs::write(&first, &bytes).unwrap();
    world.region_bytes = REGION_TOTAL_LIMIT - bytes.len() + 1;
    expect_error(world.chunk(0, 0), REGION_BUDGET);

    let mut world = SavedWorld::open(save.path()).unwrap();
    for rx in 0..=MAX_REGIONS as i32 {
        let cx = rx * 32;
        fs::write(
            region.join(format!("r.{rx}.0.mca")),
            region_with_chunk(cx, 0, 2, &chunk(cx, 0, vec![])),
        )
        .unwrap();
        if rx < MAX_REGIONS as i32 {
            assert!(world.chunk(cx, 0).is_ok());
        } else {
            expect_error(world.chunk(cx, 0), REGION_BUDGET);
        }
    }
    assert_eq!(world.snapshot_hashes().len(), MAX_REGIONS + 1);
}

fn census_section(y: i8, points: &[(usize, usize, usize, i8)]) -> Compound {
    let mut blocks = vec![0; 4096];
    for &(x, y, z, block) in points {
        blocks[y * 256 + z * 16 + x] = block;
    }
    compound! {
        "Y" => y,
        "Blocks" => Value::ByteArray(blocks),
        "Data" => Value::ByteArray(vec![0; 2048]),
    }
}

const GOLD_PLAN: &str = concat!(
    "World seed: -42\n",
    "Combined schematic minimum corner: -31, 10, -8\n",
    "portal blocks: y=0..15\n",
    "Tick #1; list index 0; chunk (-2, -1)\n",
    "Tick #2; list index 1; chunk (-1, -1) PORTAL\n",
);

#[test]
fn gold_prefix_requires_a_unique_sequence_ending_at_the_portal() {
    for plan in [
        GOLD_PLAN.replace("#2", "#0"),
        GOLD_PLAN.replace("#2", "#1"),
        GOLD_PLAN.replace("(-1, -1)", "(-2, -1)"),
        GOLD_PLAN.replace("0..15", "16..15"),
        GOLD_PLAN.replace("0..15", "240..256"),
    ] {
        assert!(crate::gold_tick_prefix(&plan).is_err(), "{plan}");
    }
}

#[test]
fn gold_census_counts_exact_prefix_and_follows_lava_outside_it() {
    let save = save();
    let mut bytes = region_with_chunk(
        -2,
        -1,
        2,
        &chunk(
            -2,
            -1,
            vec![
                census_section(0, &[(0, 10, 8, 2), (1, 10, 8, 2), (15, 10, 8, 10)]),
                census_section(1, &[(3, 4, 8, 4)]),
            ],
        ),
    );
    append(
        &mut bytes,
        -1,
        -1,
        2,
        &compress(
            &encode(&chunk(
                -1,
                -1,
                vec![census_section(0, &[(0, 10, 8, 11), (1, 10, 8, 2)])],
            )),
            2,
        ),
    );
    let region = save.path().join("region/r.-1.-1.mca");
    fs::write(&region, &bytes).unwrap();
    let mut world = SavedWorld::open(save.path()).unwrap();
    let census = saved_census(
        &mut world,
        "Gold",
        GOLD_PLAN,
        [15, 1, 1],
        &json!({}),
        |states| {
            assert_eq!(states.iter().copied().collect::<Vec<_>>(), [32, 64, 160]);
            Ok(TickFlagMapping {
                runtime_sha256: "synthetic-digest".into(),
                profile_id: "synthetic-profile".into(),
                tick_flags: BTreeMap::from([(32, true), (64, false), (160, false)]),
            })
        },
    )
    .unwrap();
    assert_eq!(census["schema"], "saved-census-v1");
    assert_eq!(census["complete"], false);
    assert_eq!(census["tick_flag_runtime_sha256"], "synthetic-digest");
    assert_eq!(census["tick_flag_profile_id"], "synthetic-profile");
    assert_eq!(
        census["saved_material_counts"],
        json!({"32": 2, "64": 1, "160": 1})
    );
    assert!(census_report(&census).contains(r#""saved_material_counts":{"32":2,"64":1,"160":1}"#));
    assert_eq!(
        census["direct_tick_removals"][0]["position"],
        json!([-32, 10, -8])
    );
    assert_eq!(
        census["protected_direct_tick_overlaps"][0]["position"],
        json!([-31, 10, -8])
    );
    assert_eq!(
        census["connected_lava_replacements"][0]["position"],
        json!([-16, 10, -8])
    );
    assert_eq!(census["protected_connected_lava"], json!([[-17, 10, -8]]));
    assert_eq!(
        census["footprint"],
        json!([
            {"chunk": [-2, -1], "y_max_exclusive": 256},
            {"chunk": [-1, -1], "y_max_exclusive": 0},
        ])
    );
    assert_eq!(census["settings"]["generatorName"], "default");
    assert_eq!(census["settings"]["raining"], json!(null));
    assert_eq!(
        census["inspected_chunks"][0]["excluded_counts"],
        json!({"TileTicks": null, "Entities": 0, "TileEntities": 1})
    );
    assert_eq!(census["inspected_chunks"].as_array().unwrap().len(), 2);
    assert_eq!(fs::read(region).unwrap(), bytes);
}

#[test]
fn iron_census_and_report_keep_plan_provenance() {
    let save = save();
    let bytes = region_with_chunk(-2, -1, 2, &chunk(-2, -1, vec![]));
    fs::write(save.path().join("region/r.-1.-1.mca"), bytes).unwrap();
    let mut world = SavedWorld::open(save.path()).unwrap();
    let plan = concat!(
        "World seed: -42\n",
        "Combined schematic minimum corner: 0, 40, 0\n",
        "Player position: -24.5, 64, -8.5\n",
        "Server view distance: 0\n",
    );
    let census = saved_census(
        &mut world,
        "Iron",
        plan,
        [1, 1, 1],
        &json!({"generator_options": "🌲\0"}),
        |states| {
            assert!(states.is_empty());
            Ok(TickFlagMapping {
                runtime_sha256: "synthetic".into(),
                profile_id: "synthetic".into(),
                tick_flags: BTreeMap::new(),
            })
        },
    )
    .unwrap();
    assert_eq!(
        census["footprint"],
        json!([{"chunk": [-2, -1], "y_max_exclusive": 256}])
    );
    assert_eq!(census["supplied_player_position"], "-24.5, 64, -8.5");
    assert_eq!(census["supplied_view"], 0);
    assert!(census["unknown_operations"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .as_str()
        .unwrap()
        .starts_with("Iron has no verified"));
    let report = census_report(&census);
    let encoded = report.lines().nth(3).unwrap();
    assert!(encoded.contains(r#""generator_options":"\ud83c\udf32\u0000""#));
    assert!(encoded.starts_with(
        r#"{"caps":{"blocks":16777216,"chunks":512,"connected_lava":50000,"records":100000}"#
    ));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(encoded).unwrap(),
        census
    );
}

#[test]
fn census_rejects_incomplete_scope_and_tick_flag_maps() {
    let save = save();
    let bytes = region_with_chunk(
        -2,
        -1,
        2,
        &chunk(-2, -1, vec![census_section(0, &[(0, 0, 0, 1)])]),
    );
    fs::write(save.path().join("region/r.-1.-1.mca"), bytes).unwrap();
    let mut world = SavedWorld::open(save.path()).unwrap();
    let lookup = |_: &BTreeSet<u16>| panic!("palette lookup happened before validation");
    expect_error(
        saved_census(
            &mut world,
            "Gold",
            GOLD_PLAN,
            [1; 3],
            &json!({"mods": ["example"]}),
            lookup,
        ),
        "modified registry",
    );
    expect_error(
        saved_census(
            &mut world,
            "Gold",
            GOLD_PLAN,
            [1; 3],
            &json!({"dimension": "Nether"}),
            lookup,
        ),
        "routing",
    );
    expect_error(
        saved_census(
            &mut world,
            "Gold",
            GOLD_PLAN,
            [1; 3],
            &json!({"version": "1.13"}),
            lookup,
        ),
        "DataVersion 1343",
    );
    expect_error(
        saved_census(
            &mut world,
            "Gold",
            &GOLD_PLAN.replace("-42", "42"),
            [1; 3],
            &json!({}),
            lookup,
        ),
        "different world seed",
    );
    expect_error(
        saved_census(
            &mut world,
            "Gold",
            &GOLD_PLAN.replace("(-1, -1)", "(-2, -1)"),
            [1; 3],
            &json!({}),
            lookup,
        ),
        "duplicate ticking chunks",
    );
    expect_error(
        saved_census(&mut world, "Gold", GOLD_PLAN, [0, 1, 1], &json!({}), lookup),
        "positive protected build dimensions",
    );
    expect_error(
        saved_census(&mut world, "Gold", GOLD_PLAN, [1; 3], &json!({}), lookup),
        "chunk (-1, -1) has not been saved",
    );

    let plan = GOLD_PLAN
        .replace("Tick #1; list index 0; chunk (-2, -1)\n", "")
        .replace("#2", "#1")
        .replace("(-1, -1)", "(-2, -1)")
        .replace("y=0..15", "y=16..31");
    expect_error(
        saved_census(&mut world, "Gold", &plan, [1; 3], &json!({}), |states| {
            assert_eq!(states.iter().copied().collect::<Vec<_>>(), [16]);
            Ok(TickFlagMapping {
                runtime_sha256: "synthetic".into(),
                profile_id: "synthetic".into(),
                tick_flags: BTreeMap::new(),
            })
        }),
        "native tick-flag mapping missing states",
    );
}
