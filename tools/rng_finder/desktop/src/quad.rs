use std::collections::BTreeMap;

pub fn validate_perimeter_file(path:&str,values:&BTreeMap<String,String>)->Result<(),(&'static str,String)> {
    let check=||->Option<()> {
        if std::fs::metadata(path).ok()?.len()>4*1024*1024 {return None;}
        let bytes=std::fs::read(path).ok()?;
        if bytes.len()>4*1024*1024 {return None;}
        let value:serde_json::Value=serde_json::from_slice(&bytes).ok()?;
        if value["schema"]!="quad-perimeter-search-v1" {return None;}
        let integer=|key:&str| values.get(key)?.parse::<u64>().ok();
        values.get("quad_seed")?.parse::<i64>().ok()?;
        let center=values.get("quad_center")?.split(',').map(|n|n.trim().parse::<i64>()).collect::<Result<Vec<_>,_>>().ok()?;
        if center.len()!=2 || center.iter().any(|n|!(-30000000..=30000000).contains(n)) {return None;}
        let radius=match values.get("quad_search")?.as_str() {"Known region"=>0,"Region radius"=>integer("quad_radius")?,_=>return None};
        let low=integer("quad_low")?;let high=integer("quad_high")?;
        let mut heights=values.get("quad_heights")?.split(',').map(|n|n.trim().parse::<u64>()).collect::<Result<Vec<_>,_>>().ok()?;
        let count=heights.len() as u64;heights.sort_unstable();heights.dedup();
        if radius>2 || low>high || high>1000 || count==0 || count>6 || heights.len() as u64!=count || heights.iter().any(|n|!(2..=253).contains(n)) {return None;}
        if (2*radius+1).pow(2).checked_mul(high-low+1)?.checked_mul(count)?>64 {return None;}
        Some(())
    };
    check().ok_or(("arithmetic_request","Choose a perimeter search JSON with at most64 region/advance/height candidates (4MiB maximum).".into()))
}

/// Reject oversized schedules before even starting the Python worker.
pub fn validate_size(values: &BTreeMap<String,String>) -> Result<(), (&'static str,String)> {
    let integer=|key: &'static str, high:u32| -> Result<u32,(&'static str,String)> {
        values.get(key).and_then(|v|v.parse::<u32>().ok()).filter(|n|*n<=high)
            .ok_or((key,format!("Enter an integer from0 to{high}.")))
    };
    let radius=integer("quad_radius",8)?;
    let low=integer("quad_low",1000)?;
    let high=integer("quad_high",1000)?;
    if low>high {return Err(("quad_high","End advance must be at least start advance.".into()));}
    let width=if values.get("quad_search").map(String::as_str)==Some("Known region") {1} else {2*radius+1};
    if width*width*(high-low+1)>100000 {return Err(("quad_high","At most100000 region/advance pairs; reduce radius or advances.".into()));}
    Ok(())
}
