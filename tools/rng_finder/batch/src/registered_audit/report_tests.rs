use super::validate;
use serde_json::{json, Value};

// SHA-256 of the fixture requests serialized by Python with sorted keys and
// separators=(',', ':'). The requests contain only ASCII strings.
const ARITHMETIC_SHA: &str = "a4e73c3a358a96aaec5cf614da0157178a6839eadf832e3cb53668bf362b9e1d";
const UNAVAILABLE_SHA: &str = "d12c4906f901d663fc49932ff4a4d0051ad0f9489e8c2106be2ba5f23f9ed38f";
const REPLAY_SHA: &str = "13060a55d36428c35ec1a702261425ea0ef963ba1d036dfda421a337aa99b021";

fn arithmetic() -> (Value, Value) {
    let request = json!({
        "schema":"mwr-arithmetic-v1", "mode":"arithmetic",
        "profile":{"manifest":"/synthetic/profile.json", "sha256":"a".repeat(64)},
        "events":[
            {"id":"seed", "type":"seed", "owner":"world", "external_seed":"0"},
            {"id":"draw", "type":"next_bits", "owner":"world", "bits":31,
             "entry_state":"25214903917", "continues":"seed"}
        ],
        "limits":{"max_raw_draws":2}
    });
    let report = json!({
        "schema":"mwr-arithmetic-v1", "mode":"arithmetic", "profile":request["profile"],
        "input_sha256":ARITHMETIC_SHA, "status":"arithmetic_ok", "completed_raw_draws":1,
        "events":[
            {"id":"seed", "type":"seed", "owner":"world", "interpretation":"declared_entry_arithmetic",
             "state_before":null, "state_after":"25214903917", "raw_draws":0,
             "rejections":0, "calls":[], "value":"25214903917"},
            {"id":"draw", "type":"next_bits", "owner":"world", "interpretation":"declared_entry_arithmetic",
             "state_before":"25214903917", "state_after":"205749139540596", "raw_draws":1,
             "rejections":0, "calls":[], "value":1569741360}
        ]
    });
    (request, report)
}

fn replay() -> (Value, Value) {
    let (mut request, mut report) = arithmetic();
    let evidence = "b".repeat(64);
    request["mode"] = json!("conditional_replay");
    request["events"].as_array_mut().unwrap().insert(
        1,
        json!({"id":"gate", "type":"oracle_branch", "native_symbol":"WorldEntitySpawner.findChunksForSpawning",
               "gate":"category", "supplied_outcome":false, "calls":[], "evidence_sha256":evidence}),
    );
    report["mode"] = json!("conditional_replay");
    report["status"] = json!("replay_ok");
    report["input_sha256"] = json!(REPLAY_SHA);
    let events = report["events"].as_array_mut().unwrap();
    for event in events.iter_mut() {
        event["interpretation"] = json!("replay");
    }
    events.insert(
        1,
        json!({"id":"gate", "type":"oracle_branch", "interpretation":"replay",
               "supplied_outcome":false, "evidence_sha256":evidence}),
    );
    (request, report)
}

#[test]
fn accepts_completed_arithmetic_and_replay() -> crate::Result<()> {
    let (request, report) = arithmetic();
    validate(&request, &report)?;
    let (request, report) = replay();
    validate(&request, &report)
}

#[test]
fn rejects_changed_engine_fields_digest_and_completed_count() {
    let (request, report) = arithmetic();
    for (pointer, value) in [
        ("/events/1/owner", json!("global")),
        ("/events/1/interpretation", json!("replay")),
        ("/events/1/state_before", json!("25214903918")),
        ("/events/1/state_after", json!("205749139540597")),
        ("/events/1/value", json!(1569741361)),
        ("/events/1/rejections", json!(1)),
        ("/events/1/calls", json!([[2, 0, 1]])),
        ("/completed_raw_draws", json!(2)),
        ("/input_sha256", json!("0".repeat(64))),
    ] {
        let mut changed = report.clone();
        *changed.pointer_mut(pointer).unwrap() = value;
        assert!(validate(&request, &changed).is_err(), "{pointer}");
    }
    let mut overcounted = report.clone();
    overcounted["events"][1]["raw_draws"] = json!(2);
    overcounted["completed_raw_draws"] = json!(2);
    assert!(validate(&request, &overcounted).is_err());

    let mut missing = report;
    missing["events"].as_array_mut().unwrap().pop();
    missing["completed_raw_draws"] = json!(0);
    assert!(validate(&request, &missing).is_err());
}

#[test]
fn rejects_changed_replay_oracle_outcome_and_evidence() {
    let (request, report) = replay();
    for (field, value) in [
        ("supplied_outcome", json!(true)),
        ("evidence_sha256", json!("c".repeat(64))),
        ("interpretation", json!("declared_entry_arithmetic")),
        ("raw_draws", json!(0)),
    ] {
        let mut changed = report.clone();
        changed["events"][1][field] = value;
        assert!(validate(&request, &changed).is_err(), "{field}");
    }
}

#[test]
fn accepts_only_the_unavailable_prefix_at_the_actual_budget_boundary() -> crate::Result<()> {
    let (mut request, mut report) = arithmetic();
    request["limits"]["max_raw_draws"] = json!(1);
    request["events"].as_array_mut().unwrap().push(json!({
        "id":"next", "type":"next_bits", "owner":"world", "bits":31,
        "entry_state":"205749139540596", "continues":"draw"
    }));
    report["input_sha256"] = json!(UNAVAILABLE_SHA);
    report["status"] = json!("unavailable");
    report["unavailable"] = json!({"event_id":"next", "reason":"raw_draw_budget"});
    validate(&request, &report)?;

    let mut wrong_reason = report.clone();
    wrong_reason["unavailable"]["reason"] = json!("height_fallback");
    assert!(validate(&request, &wrong_reason).is_err());

    report["events"].as_array_mut().unwrap().pop();
    report["completed_raw_draws"] = json!(0);
    report["unavailable"]["event_id"] = json!("draw");
    assert!(validate(&request, &report).is_err());
    Ok(())
}

#[test]
fn truncates_replay_before_the_first_unsupported_oracle_branch() -> crate::Result<()> {
    for (field, value) in [
        ("gate", json!("unknown_gate")),
        (
            "native_symbol",
            json!("WorldServer.canCreatureTypeSpawnHere"),
        ),
        (
            "calls",
            json!([{"id":"nested", "type":"next_int_unbounded", "owner":"world",
                    "entry_state":"205749139540596", "continues":"draw"}]),
        ),
    ] {
        let (mut request, mut report) = replay();
        let mut branch = request["events"][1].clone();
        branch["id"] = json!("unsupported");
        branch[field] = value;
        let reason = format!(
            "unsupported_branch_consumption:{}",
            branch["native_symbol"].as_str().unwrap()
        );
        let mut later = request["events"][1].clone();
        later["id"] = json!("later");
        later["gate"] = json!("another_unknown_gate");
        request["events"]
            .as_array_mut()
            .unwrap()
            .extend([branch, later]);
        report["input_sha256"] = json!(crate::populated::request_key(&request));
        report["status"] = json!("unavailable");
        report["unavailable"] = json!({"event_id":"unsupported", "reason":reason});
        validate(&request, &report)?;

        let mut wrong_cutoff = report.clone();
        wrong_cutoff["unavailable"]["event_id"] = json!("later");
        assert!(validate(&request, &wrong_cutoff).is_err(), "{field}");

        let mut extra = report["events"][1].clone();
        extra["id"] = json!("unsupported");
        report["events"].as_array_mut().unwrap().push(extra);
        assert!(validate(&request, &report).is_err(), "{field}");
    }
    Ok(())
}

#[test]
fn earlier_draw_exhaustion_takes_precedence_over_an_unsupported_branch() -> crate::Result<()> {
    let (mut request, mut report) = replay();
    request["limits"]["max_raw_draws"] = json!(1);
    let mut branch = request["events"][1].clone();
    branch["id"] = json!("unsupported");
    branch["gate"] = json!("unknown_gate");
    let reason = format!(
        "unsupported_branch_consumption:{}",
        branch["native_symbol"].as_str().unwrap()
    );
    request["events"].as_array_mut().unwrap().extend([
        json!({"id":"budget-stop", "type":"next_bits", "owner":"world", "bits":31,
               "entry_state":"205749139540596", "continues":"draw"}),
        branch,
    ]);
    report["input_sha256"] = json!(crate::populated::request_key(&request));
    report["status"] = json!("unavailable");
    report["unavailable"] = json!({"event_id":"budget-stop", "reason":"raw_draw_budget"});
    validate(&request, &report)?;

    report["unavailable"] = json!({"event_id":"unsupported", "reason":reason});
    assert!(validate(&request, &report).is_err());
    Ok(())
}
