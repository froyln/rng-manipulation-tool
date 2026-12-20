use crate::Result;
use serde_json::Value;

pub(super) fn validate(event: &Value, profile: &Value) -> Result<()> {
    if event["owner"] != "world" {
        return Err("Invalid chunk proposal owner".into());
    }
    let [x, z]: [i32; 2] = serde_json::from_value(event["chunk"].clone())?;
    let index = event["order_index"]
        .as_u64()
        .filter(|&index| index <= 224)
        .ok_or("Invalid chunk proposal order index")? as usize;
    if profile["environment"]["order"].get(index) != Some(&event["chunk"]) {
        return Err("Chunk proposal differs from the registered chunk order".into());
    }

    let heights = &event["heights"];
    let segment = &event["top_filled_segment"];
    validate_column(heights, segment)?;

    let key = format!("{x},{z}");
    if !profile["columns"][key].as_object().is_some_and(|column| {
        column.len() == 2
            && column.get("heights") == Some(heights)
            && column.get("top_filled_segment") == Some(segment)
    }) {
        return Err("Chunk proposal differs from the registered column".into());
    }
    Ok(())
}

pub(super) fn validate_column(heights: &Value, segment: &Value) -> Result<()> {
    if !heights.as_array().is_some_and(|values| {
        values.len() == 256
            && values
                .iter()
                .all(|height| height.as_u64().is_some_and(|value| value <= 256))
    }) {
        return Err("Invalid chunk proposal heights".into());
    }
    if !segment
        .as_u64()
        .is_some_and(|value| value <= 240 && value % 16 == 0)
    {
        return Err("Invalid chunk proposal top filled segment".into());
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const KEY: &str = "-2,-17";

    fn fixture() -> (Value, Value) {
        let mut heights = vec![64; 256];
        heights[0] = 0;
        heights[255] = 256;
        let event = json!({"owner":"world", "chunk":[-2,-17], "order_index":224,
                           "heights":heights, "top_filled_segment":240});
        let mut order: Vec<_> = (0..225).map(|x| json!([x, 1])).collect();
        order[224] = event["chunk"].clone();
        let profile = json!({"environment":{"order":order}, "columns":{
            (KEY): {"heights":heights, "top_filled_segment":240}
        }});
        (event, profile)
    }

    #[test]
    fn accepts_negative_chunks_and_inclusive_bounds() -> Result<()> {
        let (mut event, mut profile) = fixture();
        validate(&event, &profile)?;
        profile["environment"]["order"]
            .as_array_mut()
            .unwrap()
            .swap(0, 224);
        event["order_index"] = json!(0);
        event["top_filled_segment"] = json!(0);
        profile["columns"][KEY]["top_filled_segment"] = json!(0);
        validate(&event, &profile)
    }

    #[test]
    fn rejects_invalid_event_address() {
        let (event, mut profile) = fixture();
        profile["environment"]["order"]
            .as_array_mut()
            .unwrap()
            .push(event["chunk"].clone());
        for (field, value) in [
            ("owner", json!("chunk")),
            ("chunk", json!([-2])),
            ("chunk", json!([-2, -17, 0])),
            ("chunk", json!([2147483648_i64, -17])),
            ("chunk", json!([-2, -2147483649_i64])),
            ("order_index", json!(-1)),
            ("order_index", json!(225)),
            ("order_index", json!(224.0)),
            ("order_index", json!(223)),
        ] {
            let mut event = event.clone();
            event[field] = value;
            assert!(validate(&event, &profile).is_err(), "{field}");
        }
    }

    #[test]
    fn rejects_invalid_height_data_even_when_the_profile_agrees() {
        let (event, profile) = fixture();
        let heights_with = |value| {
            let mut heights = event["heights"].clone();
            heights[0] = value;
            heights
        };
        for (field, value) in [
            ("heights", json!(vec![64; 255])),
            ("heights", json!(vec![64; 257])),
            ("heights", heights_with(json!(-1))),
            ("heights", heights_with(json!(257))),
            ("heights", heights_with(json!(0.0))),
            ("top_filled_segment", json!(-16)),
            ("top_filled_segment", json!(256)),
            ("top_filled_segment", json!(239)),
            ("top_filled_segment", json!(240.0)),
        ] {
            let (mut event, mut profile) = (event.clone(), profile.clone());
            event[field] = value.clone();
            profile["columns"][KEY][field] = value;
            assert!(validate(&event, &profile).is_err(), "{field}");
        }
    }

    #[test]
    fn rejects_missing_or_different_profile_metadata() {
        let (event, profile) = fixture();
        assert!(validate(&event, &json!({})).is_err());
        let mut bad_order = profile.clone();
        bad_order["environment"]["order"] = json!({"224": [-2, -17]});
        assert!(validate(&event, &bad_order).is_err());

        let mut short_order = profile.clone();
        short_order["environment"]["order"]
            .as_array_mut()
            .unwrap()
            .pop();
        assert!(validate(&event, &short_order).is_err());

        for (field, value) in [
            ("heights", json!(vec![1; 256])),
            ("top_filled_segment", json!(224)),
            ("unexpected", json!(true)),
        ] {
            let mut profile = profile.clone();
            profile["columns"][KEY][field] = value;
            assert!(validate(&event, &profile).is_err(), "{field}");
        }
    }
}
