use super::{Compound, Point, Regex, Result, Value};
use std::collections::BTreeSet;

pub struct Region {
    pub seed: i64,
    pub points: Vec<Point>,
    pub air: BTreeSet<Point>,
    pub portals: BTreeSet<Point>,
    pub control: Option<Point>,
    pub slime_targets: Vec<Point>,
    pub bounds: [i32; 6],
}

fn position(m: &regex::Captures) -> Result<Point> {
    let p = (
        m[1].parse::<i32>()?,
        m[2].parse::<i32>()?,
        m[3].parse::<i32>()?,
    );
    if p.0.unsigned_abs() > 31_000_000
        || p.2.unsigned_abs() > 31_000_000
        || p.1.unsigned_abs() > 32767
    {
        return Err("Invalid scan coordinate".into());
    }
    Ok(p)
}

fn find(plan: &str, field: &str) -> Result<Option<Point>> {
    Regex::new(&format!(
        r"{}:\s*(-?\d+),\s*(-?\d+),\s*(-?\d+)",
        regex::escape(field)
    ))?
    .captures(plan)
    .map(|m| position(&m))
    .transpose()
}

impl Region {
    pub fn build(mut root: Compound, plan: &str) -> Result<Self> {
        let seed = Regex::new(r"World seed: (-?\d+)")?
            .captures(plan)
            .ok_or("No world seed")?[1]
            .parse()?;
        let (x, y, z) = find(plan, "Combined schematic minimum corner")?
            .ok_or("No schematic minimum corner")?;
        let size = |k: &str| match root.get(k) {
            Some(Value::Short(n)) if *n > 0 => Ok(i32::from(*n)),
            _ => Err("Invalid schematic dimensions"),
        };
        let (w, h, d) = (size("Width")?, size("Height")?, size("Length")?);
        let Some(Value::ByteArray(blocks)) = root.remove("Blocks") else {
            return Err("Missing schematic blocks".into());
        };
        if w as usize * h as usize * d as usize != blocks.len() {
            return Err("Incorrect schematic array length".into());
        }
        let mut points = BTreeSet::new();
        for (i, &block) in blocks.iter().enumerate() {
            if block != 0 {
                let i = i as i32;
                points.insert((x + i % w, y + i / w / d, z + i / w % d));
            }
        }
        let mut air = BTreeSet::new();
        let mut targets = vec![];
        let slime = Regex::new(r"(?m)^Target: slime$")?.is_match(plan);
        if let Some(section) =
            Regex::new(r"(?s)Modeled spawn-attempt positions.*?:\n(.*?)\n\n")?.captures(plan)
        {
            let target = Regex::new(r"(?m)^Target: (\w+)")?
                .captures(plan)
                .ok_or("No mob target for modeled spawn-attempt positions")?;
            let mob = &target[1];
            let height = match mob {
                "enderman" | "slime" => 3,
                "spider" => 1,
                _ => 2,
            };
            let radius = i32::from(matches!(mob, "spider" | "slime"));
            for m in
                Regex::new(r"\d+\.\s*(-?\d+),\s*(-?\d+),\s*(-?\d+)")?.captures_iter(&section[1])
            {
                let p @ (a, b, c) = position(&m)?;
                targets.push(p);
                for dx in -radius..=radius {
                    for dz in -radius..=radius {
                        for dy in 0..height {
                            air.insert((a + dx, b + dy, c + dz));
                        }
                    }
                }
            }
            if let Some(r) =
                Regex::new(r"Mob roof bounds: (-?\d+), (\d+), (-?\d+) to (-?\d+), \d+, (-?\d+)")?
                    .captures(plan)
            {
                let (x0, ry, z0) = position(&r)?;
                let (x1, z1) = (r[4].parse::<i32>()?, r[5].parse::<i32>()?);
                if x0 < x || z0 < z || x1 >= x + w || z1 >= z + d || x1 < x0 || z1 < z0 {
                    return Err("Invalid roof bounds".into());
                }
                let floors: BTreeSet<_> = targets.iter().map(|&(a, b, c)| (a, b - 1, c)).collect();
                for a in x0..=x1 {
                    for c in z0..=z1 {
                        for b in ry - 4..ry {
                            if !floors.contains(&(a, b, c)) {
                                air.insert((a, b, c));
                            }
                        }
                    }
                }
            }
        }
        if slime && targets.is_empty() {
            return Err("Slime biome eligibility requires explicit nonempty modeled spawn-attempt coordinates.".into());
        }
        if !slime {
            targets.clear()
        }
        let mut portals = BTreeSet::new();
        if let Some((a, b, c)) = find(plan, "Modeled first golem spawn block")? {
            for px in a - 1..=a {
                for py in b..b + 4 {
                    for pz in c - 1..=c {
                        if (x..x + w).contains(&px)
                            && (y..y + h).contains(&py)
                            && (z..z + d).contains(&pz)
                            && blocks[(((py - y) * d + (pz - z)) * w + (px - x)) as usize] == 90
                        {
                            portals.insert((px, py, pz));
                        } else {
                            air.insert((px, py, pz));
                        }
                    }
                }
            }
        }
        points.extend(air.iter().copied());
        for p in &portals {
            points.remove(p);
        }
        let control = find(plan, "Height control block (stone)")?;
        if let Some((a, b, c)) = control {
            points.extend((b + 1..256).map(|py| (a, py, c)))
        }
        Ok(Self {
            seed,
            points: points.into_iter().collect(),
            air,
            portals,
            control,
            slime_targets: targets,
            bounds: [x, y, z, x + w - 1, y + h - 1, z + d - 1],
        })
    }
}
