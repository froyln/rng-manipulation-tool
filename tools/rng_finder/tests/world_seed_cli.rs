#![cfg(unix)]
use flate2::{write::GzEncoder, Compression};
use std::{ffi::OsStr, fs, os::unix::ffi::OsStrExt, process::Command};
use valence_nbt::compound;

#[test]
fn world_seed_accepts_a_non_utf8_save_path_without_mutating_it() {
    let save = std::env::temp_dir()
        .join(format!("rng-cli-world-{}", std::process::id()))
        .with_extension(OsStr::from_bytes(b"\xff"));
    fs::create_dir(&save).unwrap();
    fs::create_dir(save.join("region")).unwrap();
    let level = compound! {
        "Data" => compound! {
            "DataVersion" => 1343_i32, "RandomSeed" => i64::MIN, "Time" => 1_i64
        }
    };
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    valence_nbt::to_binary(&level, &mut encoder, "").unwrap();
    let bytes = encoder.finish().unwrap();
    let path = save.join("level.dat");
    fs::write(&path, &bytes).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_rng-finder"))
        .env_clear()
        .env("PATH", "")
        .arg("--world-seed")
        .arg(&save)
        .output()
        .unwrap();
    assert!(result.status.success(), "{:?}", result.stderr);
    assert_eq!(result.stdout, b"-9223372036854775808\n");
    assert_eq!(fs::read(path).unwrap(), bytes);
    assert_eq!(save.read_dir().unwrap().count(), 2);
    fs::remove_dir_all(save).unwrap();
}

#[test]
fn cancelled_export_leaves_replaced_files_alone() {
    let dir = std::env::temp_dir().join(format!("rng-cli-output-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let replaced = dir.join("output");
    let partial = dir.join("partial");
    let mut files = rng_finder::OutputFiles::default();
    files.create(&replaced, b"old").unwrap();
    files.create(&partial, b"unfinished").unwrap();
    fs::remove_file(&replaced).unwrap();
    fs::write(&replaced, b"other").unwrap();
    drop(files);
    assert_eq!(fs::read(replaced).unwrap(), b"other");
    assert!(!partial.exists());
    fs::remove_dir_all(dir).unwrap();
}
