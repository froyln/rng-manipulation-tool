use super::check;
use serde_json::{json, Value};

fn request(events: Value, max_raw_draws: u64) -> Value {
    json!({"schema":"mwr-arithmetic-v1", "mode":"arithmetic", "profile":{}, "events":events,
           "limits":{"max_raw_draws":max_raw_draws}})
}

fn seed_zero_chain() -> Value {
    // OpenJDK Random(0): nextInt() is -1155484576, then nextInt(16) is 13.
    request(
        json!([
            {"id":"seed", "type":"seed", "owner":"world", "external_seed":"0"},
            {"id":"first", "type":"next_int_unbounded", "owner":"world",
             "entry_state":"25214903917", "continues":"seed"},
            {"id":"second", "type":"next_int", "owner":"world", "bound":16,
             "entry_state":"205749139540596", "continues":"first"},
            {"id":"third", "type":"next_bits", "owner":"world", "bits":32,
             "entry_state":"234029835660143", "continues":"second"}
        ]),
        3,
    )
}

#[test]
fn follows_jdk_seed_zero_state_chain() {
    assert_eq!(check(&seed_zero_chain()).unwrap(), 3);
}

#[test]
fn rejects_wrong_continuity_owner_or_state() {
    for (field, value) in [
        ("owner", json!("global")),
        ("entry_state", json!("205749139540597")),
    ] {
        let mut input = seed_zero_chain();
        input["events"][2][field] = value;
        let error = check(&input).unwrap_err().to_string();
        assert!(error.contains("continuity"), "{field}: {error}");
    }
}

#[test]
fn counts_bounded_rejections_toward_the_raw_draw_budget() {
    // OpenJDK Random(0).nextInt(1073741825) returns 516548029 after two rejections.
    let mut input = request(
        json!([
            {"id":"bounded", "type":"next_int", "owner":"world", "bound":1073741825,
             "entry_state":"25214903917"}
        ]),
        3,
    );
    assert_eq!(check(&input).unwrap(), 3);
    let row = &super::replay(&input).unwrap().rows[0];
    assert_eq!(row["calls"], json!([[1073741825, 516548029, 3]]));
    assert_eq!(row["rejections"], 2);
    assert_eq!(row["value"], 516548029);
    input["limits"]["max_raw_draws"] = json!(2);
    assert_eq!(check(&input).unwrap_err().to_string(), "raw_draw_budget");

    input["limits"]["max_raw_draws"] = json!(4);
    input["events"].as_array_mut().unwrap().push(json!({
        "id":"following", "type":"next_int_unbounded", "owner":"world",
        "entry_state":"67704983304270", "continues":"bounded"
    }));
    assert_eq!(check(&input).unwrap(), 4);
}

#[test]
fn counts_pack_walk_and_global_pack_draws() {
    for (event, cost, exit) in [
        (
            json!({"id":"pack", "type":"pack_walk", "owner":"world",
                   "position":[-30,64,12], "entry_state":"25214903917"}),
            6,
            "86990003003491",
        ),
        (
            json!({"id":"pack", "type":"pack_length", "owner":"global", "entry_state":"25214903917"}),
            2,
            "234029835660143",
        ),
    ] {
        // The states follow six JDK nextInt(6) calls and one JDK nextDouble(), respectively.
        let following = json!({"id":"following", "type":"next_bits", "owner":event["owner"],
                               "bits":1, "entry_state":exit, "continues":"pack"});
        let single = request(json!([event]), cost);
        assert_eq!(check(&single).unwrap(), cost);
        let row = &super::replay(&single).unwrap().rows[0];
        if cost == 6 {
            assert_eq!(row["value"], json!([-34, 64, 12]));
            assert_eq!(
                row["calls"],
                json!([
                    [6, 0, 1],
                    [6, 4, 1],
                    [1, 0, 1],
                    [1, 0, 1],
                    [6, 5, 1],
                    [6, 5, 1]
                ])
            );
        } else {
            assert_eq!(row["double_bits"], "3fe764168ea6ca89");
            assert_eq!(row["value"], 3);
        }
        assert_eq!(
            check(&request(json!([event, following]), cost + 1)).unwrap(),
            cost + 1
        );
    }
}

#[test]
fn supplied_pack_and_empty_oracle_branch_consume_no_draws() {
    let mut input = request(
        json!([
            {"id":"pack", "type":"pack_length", "owner":"global", "source":"oracle",
             "double_bits":"3fe0000000000000"},
            {"id":"gate", "type":"oracle_branch", "native_symbol":"WorldEntitySpawner.findChunksForSpawning",
             "gate":"category", "supplied_outcome":false, "calls":[], "evidence_sha256":"a".repeat(64)}
        ]),
        1,
    );
    input["mode"] = json!("conditional_replay");
    assert_eq!(check(&input).unwrap(), 0);
}

#[test]
fn chunk_proposal_uses_the_height_at_the_sampled_column() {
    // OpenJDK draws x=9 and z=10. Its next sample passes bound 16, but rejects
    // bound 272 once before producing y=259. Only the sampled column is tall.
    let mut input = request(
        json!([
            {"id":"chunk", "type":"chunk_proposal", "owner":"world", "chunk":[-2,3], "order_index":224,
             "entry_state":"121159039257949", "heights":vec![0;256], "top_filled_segment":240}
        ]),
        4,
    );
    assert_eq!(check(&input).unwrap(), 3);
    input["events"][0]["heights"][10 * 16 + 9] = json!(256);
    assert_eq!(check(&input).unwrap(), 4);
    let row = &super::replay(&input).unwrap().rows[0];
    assert_eq!(row["value"], json!([-23, 259, 58]));
    assert_eq!(row["y_bound"], 272);
    assert_eq!(row["rejections"], 1);
    input["events"].as_array_mut().unwrap().push(json!({
        "id":"following", "type":"next_bits", "owner":"world", "bits":1,
        "entry_state":"281424546902833", "continues":"chunk"
    }));
    input["limits"]["max_raw_draws"] = json!(5);
    assert_eq!(check(&input).unwrap(), 5);
}
