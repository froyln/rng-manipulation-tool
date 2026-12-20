use super::{geometry::Region, Result};
use std::collections::BTreeSet;

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (data, rest) = self
            .0
            .split_at_checked(n)
            .ok_or("Terrain scan returned incomplete data.")?;
        self.0 = rest;
        Ok(data)
    }
    fn int(&mut self) -> Result<i32> {
        Ok(i32::from_be_bytes(self.take(4)?.try_into()?))
    }
    fn text(&mut self) -> Result<&'a str> {
        let len = u16::from_be_bytes(self.take(2)?.try_into()?);
        Ok(std::str::from_utf8(self.take(usize::from(len))?)?)
    }
}

pub fn summarize(region: &Region, limit: u32, data: &[u8]) -> Result<(bool, String)> {
    let mut r = Reader(data);
    let count = r.int()?;
    let points = &region.points;
    if count == -2 {
        let target = (r.int()?, r.int()?, r.int()?);
        return Ok((false,format!("Slime biome check rejected {target:?}: generated spawn list differs from the modeled normal-biome 515-weight list. Swamp and replacement lists are unsupported.")));
    }
    if matches!(count, -1 | -3 | -4) {
        let p = points
            .get(r.int()? as usize)
            .ok_or("Invalid terrain hit index")?;
        let block = r.take(1)?[0];
        if count == -1 {
            return Ok((false,format!("Seed terrain scan (vanilla 1.12.2 default terrain, structures enabled) rejected this candidate at the first non-structure obstruction: block ID {block} at {p:?}. Scan stopped early; no schematic from this candidate is offered.")));
        }
        let hits = r.int()?;
        let reason = if count == -4 {
            "unremovable bedrock".into()
        } else {
            format!("more than {limit} terrain blocks need clearing (at least {hits})")
        };
        return Ok((false,format!("Terrain clearance rejected: {reason}; block ID {block} at {p:?}. Scan stopped early.")));
    }
    if count as usize != points.len() {
        return Err("Terrain scan returned an incomplete block list.".into());
    }
    let ids = r.take(points.len())?;
    let structure_count = r.int()?;
    let mut structures = BTreeSet::new();
    for _ in 0..structure_count {
        structures.insert(r.text()?.split('\t').collect::<Vec<_>>());
    }
    if structure_count < 0 || !r.0.is_empty() {
        return Err("Terrain scan returned malformed structure data.".into());
    }
    let mut touching = vec![];
    let mut nearby = vec![];
    let v = region.bounds;
    for row in structures {
        let b: [i32; 6] = row[1..]
            .iter()
            .map(|s| s.parse())
            .collect::<std::result::Result<Vec<_>, _>>()?
            .try_into()
            .map_err(|_| "Invalid structure bounds")?;
        let distance: i128 = (0..3)
            .map(|i| {
                (i128::from(b[i]) - i128::from(v[i + 3]))
                    .max(i128::from(v[i]) - i128::from(b[i + 3]))
                    .max(0)
                    .pow(2)
            })
            .sum();
        if distance <= 256 {
            nearby.push((row[0], b));
        }
        if distance == 0 {
            touching.push((row[0], b));
        }
    }
    let mut hits = vec![];
    for (&p @ (x, y, z), &block) in points.iter().zip(ids) {
        if block != 0
            && !region.portals.contains(&p)
            && (region.air.contains(&p)
                || region
                    .control
                    .is_some_and(|(a, b, c)| x == a && z == c && y >= b)
                || !touching.iter().any(|(_, b)| {
                    x >= b[0] && x <= b[3] && y >= b[1] && y <= b[4] && z >= b[2] && z <= b[5]
                }))
        {
            if block == 7 || block == 255 {
                return Ok((false,"Terrain clearance rejected: unremovable bedrock or a position outside the 1.12 build height.".into()));
            }
            hits.push((p, block));
        }
    }
    let mut lines=vec![format!("Seed terrain scan (vanilla 1.12.2 default terrain, structures enabled): {} schematic blocks checked.",points.len())];
    if !region.slime_targets.is_empty() {
        lines.push("Slime biome check: every target uses the modeled normal-biome 515-weight list in base generation.".into())
    }
    lines.push("Population decoration, scheduled fluid ticks, and prior chunk-generation history are not reproduced by this scan.".into());
    let n = hits.len();
    let clear = n <= limit as usize;
    if !clear {
        lines.push(format!("{n} schematic blocks intersect generated terrain; this candidate is rejected. Clearance limit: {limit} blocks."));
        lines.extend(
            hits.iter()
                .take(12)
                .map(|(p, b)| format!("  block ID {b} at {p:?}")),
        );
    } else if n != 0 {
        lines.push(format!("Terrain clearance required: remove or drain {n} generated terrain blocks before building. No terrain is removed by export."));
        lines.push("Clear every coordinate below, then build the schematic at its exact reported height. Contain fluids; flowing blocks can refill cleared cells. This count covers scanned obstructions only, not all excavation or RNG-consumer cleanup.".into());
        lines.extend(
            hits.iter()
                .map(|(p, b)| format!("  clear block ID {b} at {p:?}")),
        );
    }
    lines.push(format!("Terrain clearance blocks: {n}"));
    if !touching.is_empty() {
        lines.push(format!("{} generated structure bounds intersect the schematic volume (including air); inspect these before placement:",touching.len()));
    } else if !nearby.is_empty() {
        lines.push(format!("{} generated structure bounds intersect or lie within 16 blocks of the schematic volume:",nearby.len()));
    }
    for (name, [x, y, z, a, b, c]) in if touching.is_empty() {
        &nearby
    } else {
        &touching
    } {
        lines.push(format!("  {name}: {x}, {y}, {z} to {a}, {b}, {c}"));
    }
    if n == 0 && touching.is_empty() {
        lines.push(
            "No terrain or generated-structure-bounds collision found in the scanned model.".into(),
        )
    }
    Ok((clear, lines.join("\n")))
}
