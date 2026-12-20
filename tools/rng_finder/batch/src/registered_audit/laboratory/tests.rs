use super::{fixture, validate};
use serde_json::{json, Value};
use std::fs;
use tempfile::tempdir;

#[test]
fn checks_entity_policy_fields_and_external_seed_domain() {
    let research = tempdir().unwrap();
    let profile = fixture(research.path());
    for base in [10000, 20000] {
        let mut candidate = profile.clone();
        candidate["agent"]["entity_policy"]["external_base"] = json!(base);
        validate(research.path(), &candidate).unwrap();
    }
    for (field, value) in [
        ("lab", json!(false)),
        ("lab", json!(1)),
        ("external_base", json!(true)),
        ("external_base", json!(9999)),
        ("external_base", json!(10001)),
        ("external_base", json!(20001)),
        ("ordinal_start", json!(1)),
        ("gaussian_cache", json!("primed")),
    ] {
        let mut candidate = profile.clone();
        candidate["agent"]["entity_policy"][field] = value;
        assert!(validate(research.path(), &candidate).is_err(), "{field}");
    }
}

#[test]
fn requires_the_registered_order_and_loaded_chunks() {
    let research = tempdir().unwrap();
    let profile = fixture(research.path());
    validate(research.path(), &profile).unwrap();
    let mut short = profile.clone();
    let order = short["environment"]["order"].as_array_mut().unwrap();
    assert_eq!(order.len(), 225);
    order.pop();
    assert!(validate(research.path(), &short).is_err());

    let mut duplicate = profile.clone();
    duplicate["environment"]["order"][1] = profile["environment"]["order"][0].clone();
    assert!(validate(research.path(), &duplicate).is_err());

    for (field, value) in [
        ("category_flags", json!([true, true, false])),
        ("category_flags", json!([1, false, false])),
        ("loaded_and_sent", json!([])),
    ] {
        let mut candidate = profile.clone();
        candidate["environment"][field] = value;
        assert!(validate(research.path(), &candidate).is_err(), "{field}");
    }

    let path = research.path().join("stage3-evidence/manifest.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let samples = manifest["samples"].as_array().unwrap();
    assert_eq!(samples.len(), 225);
    for (sample, chunk) in samples
        .iter()
        .zip(profile["environment"]["order"].as_array().unwrap())
    {
        assert_eq!(&sample["chunk"], chunk);
    }
    let mut repeated = manifest.clone();
    repeated["samples"][1]["chunk"] = samples[0]["chunk"].clone();
    fs::write(&path, serde_json::to_vec(&repeated).unwrap()).unwrap();
    assert!(validate(research.path(), &duplicate).is_err());

    manifest["samples"].as_array_mut().unwrap().swap(0, 1);
    fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    assert!(validate(research.path(), &profile).is_err());
}

#[test]
fn requires_bounded_integer_column_heights() {
    let research = tempdir().unwrap();
    let profile = fixture(research.path());
    let (key, column) = profile["columns"]
        .as_object()
        .unwrap()
        .iter()
        .next()
        .unwrap();
    for heights in [json!(vec![0; 255]), json!(vec![0; 257])] {
        let mut candidate = profile.clone();
        candidate["columns"][key]["heights"] = heights;
        assert!(validate(research.path(), &candidate).is_err());
    }
    assert_eq!(column["heights"].as_array().unwrap().len(), 256);
    for height in [json!(-1), json!(257), json!(1.0), json!(true)] {
        let mut candidate = profile.clone();
        candidate["columns"][key]["heights"][0] = height;
        assert!(validate(research.path(), &candidate).is_err());
    }
}

#[test]
fn rejects_missing_or_malformed_evidence_and_extra_fields() {
    let research = tempdir().unwrap();
    let profile = fixture(research.path());
    for evidence in [json!(["not-a-digest"]), json!(["A".repeat(64)])] {
        let mut candidate = profile.clone();
        candidate["evidence"] = evidence;
        assert!(validate(research.path(), &candidate).is_err());
    }
    let mut missing = profile.clone();
    missing.as_object_mut().unwrap().remove("evidence");
    assert!(validate(research.path(), &missing).is_err());

    for pointer in ["", "/agent/entity_policy", "/environment"] {
        let mut candidate = profile.clone();
        candidate.pointer_mut(pointer).unwrap()["extra"] = json!(true);
        assert!(validate(research.path(), &candidate).is_err(), "{pointer}");
    }
}
