//! Compare compact P01 captures and independently recheck sealed file identities.
use crate::{
    receipt,
    receipt_result::{self, CompactCapture},
    reference::check_writes,
    side_effects::{canonical_entities, side_effects},
    snapshot::Snapshot,
    typed_storage::CanonicalStream,
    typed_trace, Result,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, fs::File, io::Read, path::Path};

fn bytes(path: &Path, cap: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(cap + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > cap {
        return Err("Compact input byte cap".into());
    }
    Ok(bytes)
}

pub fn validate(directory: &Path) -> Result<CompactCapture> {
    validate_bound(directory, crate::typed_storage::EXPECTED_TABLES_SHA256)
}

fn validate_bound(directory: &Path, expected: &str) -> Result<CompactCapture> {
    let before = receipt::inputs(directory)?;
    let raw = bytes(&directory.join("snapshot.bin"), 128 * 1024 * 1024)?;
    let snapshot = Snapshot::reference(&raw)?;
    let targets: HashSet<_> = snapshot
        .columns
        .keys()
        .filter_map(|&(phase, x, z)| (phase == 2).then_some((x, z)))
        .collect();
    let path = directory.join("trace.bin");
    if path.metadata()?.len() > typed_trace::PHYSICAL_CAP {
        return Err("Compact trace byte cap".into());
    }
    let mut stream = CanonicalStream::with_expected(
        std::io::BufReader::new(File::open(path)?.take(typed_trace::PHYSICAL_CAP + 1)),
        false,
        expected,
    )?;
    let mut trace = typed_trace::trace(&mut stream, Some(&targets))?;
    if stream.physical_bytes() > typed_trace::PHYSICAL_CAP {
        return Err("Compact trace byte cap".into());
    }
    if !raw.starts_with(stream.palette_raw()) {
        return Err("Runtime native palette differs from frozen storage palette".into());
    }
    let side = bytes(&directory.join("side-effects.bin"), 16 * 1024 * 1024)?;
    let side_effects = side_effects(&side)?;
    let input_sha256 = json!({"snapshot.bin":format!("{:x}",Sha256::digest(&raw)),
                            "trace.bin":stream.physical_sha256(),
                            "side-effects.bin":format!("{:x}",Sha256::digest(&side))});
    check_writes(
        &snapshot,
        &targets,
        &trace.last_target_writes,
        "Changed target cell lacks native write evidence",
    )?;
    trace.facts["changed_target_cells_proven"] = json!(snapshot.changed_cells);
    if snapshot.changed_cells == Some(0) || trace.cross_anchor_writes == 0 {
        return Err("Required population/cross-anchor positive coverage absent; no retry".into());
    }
    if before != receipt::inputs(directory)? {
        return Err("Candidate changed during validation".into());
    }
    Ok(CompactCapture {
        snapshot,
        trace: trace.facts,
        side_effects,
        input_sha256,
    })
}
pub fn compare_validated(a: &CompactCapture, b: &CompactCapture) -> Result<Value> {
    if a.snapshot != b.snapshot || a.trace != b.trace {
        return Err(
            "Compact arrays/boundaries/digests/counts/frontier/write/context mismatch".into(),
        );
    }
    let (left, excluded_a) = canonical_entities(&a.side_effects)?;
    let (right, excluded_b) = canonical_entities(&b.side_effects)?;
    if left != right {
        return Err("Compact native side-effect mismatch".into());
    }
    Ok(
        json!({"match":true,"trace_sha256":a.trace["sha256"],"changed_cells":a.snapshot.changed_cells,
    "excluded_uuid_fields":{"reference":excluded_a,"candidate":excluded_b},"target_influence_closed":false,
    "cleanup_ready":false,"rng_sync_proven":false}),
    )
}
pub fn compare_receipt(tool: &Path, path: &Path, digest: &str, candidate: &Path) -> Result<Value> {
    let baseline = receipt_result::decode(&receipt::load(tool, path, digest)?)?;
    let answer = compare_validated(&baseline, &validate(candidate)?)?;
    receipt::load(tool, path, digest)?;
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "run tests/check_rust_compact.py to generate the disposable Python baseline"]
    fn python_compact_fixture() -> Result<()> {
        let root = std::path::PathBuf::from(std::env::var_os("RNG_COMPACT_FIXTURE").unwrap());
        let tool = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let manifest: Value = serde_json::from_slice(&std::fs::read(root.join("manifest.json"))?)?;
        let path = root.join("baseline.receipt");
        let encoded = receipt::load(tool, &path, manifest["digest"].as_str().unwrap())?;
        let baseline = receipt_result::decode(&encoded)?;
        let capture = root.join("capture");
        // A synthetic table must always fail the release binding.
        assert!(validate(&capture).is_err());
        let candidate = validate_bound(&capture, manifest["table_digest"].as_str().unwrap())?;
        assert_eq!(baseline.input_sha256, candidate.input_sha256);
        assert_eq!(baseline.trace, candidate.trace);
        assert_eq!(baseline.snapshot, candidate.snapshot);
        assert_eq!(baseline.side_effects, candidate.side_effects);
        assert_eq!(
            compare_validated(&baseline, &candidate)?,
            manifest["comparison"]
        );
        Ok(())
    }
}
