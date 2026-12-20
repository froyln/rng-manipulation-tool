//! Command's sand detector and its separate enable and pulse routes.
use super::*;
use std::collections::BTreeMap;
type Circuit = BTreeMap<Pos, Block>;
const SUPPORT: Block = (159, 11);
const DUST: Block = (55, 0);

pub(super) fn origin(layout: &Layout) -> Pos {
    let (x, y, z) = layout.player;
    (
        x.div_euclid(16) * 16,
        y - 3,
        (z.div_euclid(16) - layout.view + 1) * 16 - 6,
    )
}

fn put(c: &mut Circuit, p: Pos, v: Block) -> Result<()> {
    if c.insert(p, v).is_some_and(|old| old != v) {
        return Err(format!("Detector routes overlap at {p:?}").into());
    }
    Ok(())
}

fn repeater((x, _, z): Pos, (a, _, b): Pos) -> Block {
    (
        93,
        if a > x {
            1
        } else if a < x {
            3
        } else if b < z {
            0
        } else {
            2
        },
    )
}

fn wire(c: &mut Circuit, path: &[Pos]) -> Result<()> {
    for (i, &p @ (x, y, z)) in path.iter().enumerate() {
        put(c, (x, y - 1, z), SUPPORT)?;
        put(
            c,
            p,
            if i != 0 && i % 14 == 0 && i + 1 < path.len() {
                repeater(p, path[i + 1])
            } else {
                DUST
            },
        )?;
    }
    Ok(())
}

fn rise(path: &mut Vec<Pos>, (mut x, mut y, mut z): Pos, target: i32, east: bool) {
    while y != target {
        let steps = (target - y).abs().min(6);
        for i in 0..steps + 3 {
            if east {
                x += 1
            } else {
                z += 1
            }
            if i < steps {
                y += (target - y).signum()
            }
            path.push((x, y, z));
        }
    }
}

fn slope(c: &mut Circuit, path: &[Pos], platform: Option<Pos>, port: Option<Pos>) -> Result<()> {
    let mut last = 0;
    for (i, &p @ (x, y, z)) in path.iter().enumerate() {
        let (a, b, d) = path[i.saturating_sub(1)];
        if i > 0 && ((x - a).abs() + (z - d).abs() != 1 || (y - b).abs() > 1) {
            return Err("Generated component at detector route has a gap; this player height/view distance cannot fit the adapter".into());
        }
        if Some(p) != port
            && !platform.is_some_and(|(px, _, pz)| (px - x).abs() <= 1 && (pz - z).abs() <= 1)
        {
            put(c, (x, y - 1, z), SUPPORT)?;
        }
        let value = if i + 1 == path.len() && platform.is_some() {
            (93, 2)
        } else if i - last >= 7 && b == y && path.get(i + 1) == Some(&(2 * x - a, y, 2 * z - d)) {
            last = i;
            repeater(p, path[i + 1])
        } else {
            if platform.is_some() && i - last > 13 {
                return Err(
                    "Tile-grid input route needs a signal refresh before its next slope".into(),
                );
            }
            if i - last > 14 {
                return Err("Detector route needs a repeater before its slope".into());
            }
            DUST
        };
        put(c, p, value)?;
    }
    Ok(())
}

fn startup(layout: &Layout, scheduled: bool) -> Result<Circuit> {
    let Layout {
        player: (x, y, z),
        grid: (gx, gy, gz),
        view,
        ..
    } = *layout;
    let mut c = Circuit::new();
    c.insert((x - 1, y, z + 1), (69, 5));
    if !scheduled {
        for i in 0..=10 {
            c.insert((x - 1, y, z - i), if i == 7 { (93, 0) } else { DUST });
            if i > 1 {
                c.insert((x - 1, y - 1, z - i), SUPPORT);
            }
        }
        return Ok(c);
    }
    let tx = gx + 202;
    if y != gy + 2 || tx < x {
        return Err("Tile-grid player and input heights/positions do not match".into());
    }
    let mut path: Vec<_> = (gz - 1..=z).rev().map(|p| (x - 1, y, p)).collect();
    path.extend((1..=5).map(|i| (x - 1 + i, y + i, gz - 1)));
    path.extend((x + 5..=tx).map(|p| (p, y + 5, gz - 1)));
    path.extend((gz..gz + 14).map(|p| (tx, y + 5, p)));
    path.extend((1..=6).map(|i| (tx, y + 5 - i, gz + 13 + i)));
    path.push((tx, y - 1, gz + 20));
    slope(&mut c, &path, Some(layout.player), None)?;
    if c.keys().any(|&(a, _, b)| {
        (a.div_euclid(16) - x.div_euclid(16)).abs() > view
            || (b.div_euclid(16) - z.div_euclid(16)).abs() > view
    }) {
        return Err("Tile-grid input route leaves the player view square".into());
    }
    Ok(c)
}

pub(super) fn route(layout: &Layout, scheduled: bool) -> Result<Marks> {
    let Layout {
        player: (x, y, z),
        grid: (gx, gy, gz),
        view,
        ..
    } = *layout;
    let (dx, _, dz) = origin(layout);
    let input_z = if scheduled { gz } else { z - 8 };
    let mut c = Circuit::new();
    put(&mut c, (x - 1, y, z - 2), (218, 3))?;
    let mut path = vec![(x - 2, y, z), (x - 3, y + 1, z), (x - 4, y + 2, z)];
    path.extend((z + 1..=z + 3).map(|p| (x - 4, y + 2, p)));
    path.extend((x - 3..=x + 10).map(|p| (p, y + 2, z + 3)));
    path.extend((dz + 10..=z + 2).rev().map(|p| (x + 10, y + 2, p)));
    path.extend((dx + 14..=x + 9).rev().map(|p| (p, y + 2, dz + 10)));
    path.push((dx + 13, y + 1, dz + 10));
    wire(&mut c, &path)?;
    c.insert((dx + 15, y + 2, dz + 10), (93, 3));
    let mut path: Vec<_> = (dx - 4..=dx + 2).rev().map(|p| (p, y, dz + 2)).collect();
    if scheduled {
        path.extend((dz + 3..gz).map(|p| (dx - 4, y, p)));
        path.extend((dx - 3..x - 1).map(|p| (p, y, gz - 1)));
        wire(&mut c, &path)?;
    } else {
        // Recurring pulses go to the clock input, never the startup piston.
        let high = (y + 12).max(gy + 18);
        rise(&mut path, (dx - 4, y, dz + 2), high, false);
        let end = path.last().unwrap().2;
        path.extend((dx - 3..gx + 200).map(|p| (p, high, end)));
        path.extend((end + 1..gz + 8).map(|p| (gx + 199, high, p)));
        path.extend((1..=6).map(|i| (gx + 199, high - i, gz + 7 + i)));
        path.extend((1..=2).map(|i| (gx + 199 - i, high - 6, gz + 13)));
        rise(&mut path, (gx + 197, high - 6, gz + 13), gy + 3, false);
        let end = path.last().unwrap().2;
        path.extend((gz + 12..=end).rev().map(|p| (gx + 198, gy + 3, p)));
        let port = (gx + 200, gy + 3, gz + 12);
        path.extend([(gx + 199, gy + 3, gz + 12), port]);
        slope(&mut c, &path, None, Some(port))?;
    }
    // Slabs isolate the held enable signal at the two crossings.
    for i in [1, 2] {
        c.insert((x + 10, y + 1, input_z - i), (44, 8));
    }
    c.insert((dx + 2, y, dz + 2), (93, 3));
    let extra = (z.div_euclid(16) - view - 1) * 16 + 8;
    let mut path: Vec<_> = (x - 1..=x + 12).map(|p| (p, y, input_z - 2)).collect();
    path.extend((extra..=input_z - 3).rev().map(|p| (x + 12, y, p)));
    path.extend((dx - 32..=x + 11).rev().map(|p| (p, y, extra)));
    wire(&mut c, &path)?;
    wire(
        &mut c,
        &(x + 13..dx + 48).map(|p| (p, y, extra)).collect::<Vec<_>>(),
    )?;
    if !scheduled {
        c.insert((x - 1, y, z - 7), (93, 0));
        for i in [5, 10] {
            c.insert((x + i, y, z - 10), (93, 1));
        }
        let high = (y + 5).max(gy + 10);
        let start = (x + 12, y, z - 10);
        let mut path = vec![];
        rise(&mut path, start, high, true);
        if path.last().unwrap().0 > gx + 220 {
            path.clear();
            rise(&mut path, start, high, false);
        }
        let &(end_x, _, end_z) = path.last().unwrap();
        path.extend((end_x + 1..=gx + 220).map(|p| (p, high, end_z)));
        path.extend((end_z + 1..gz - 9).map(|p| (gx + 220, high, p)));
        path.extend((gx + 188..gx + 220).rev().map(|p| (p, high, gz - 10)));
        rise(&mut path, (gx + 188, high, gz - 10), gy + 7, false);
        let end = path.last().unwrap().2;
        path.extend((end + 1..gz - 1).map(|p| (gx + 188, gy + 7, p)));
        slope(&mut c, &path, None, None)?;
        c.insert((gx + 188, gy + 7, gz - 2), (93, 2));
        c.insert((gx + 188, gy + 6, gz - 1), SUPPORT);
        c.insert((gx + 188, gy + 7, gz - 1), (33, 3));
    }
    let mut merged = startup(layout, scheduled)?;
    for (p, v) in c {
        if merged
            .insert(p, v)
            .is_some_and(|old| old != v && v.0 != 218)
        {
            return Err(format!("Detector startup conflicts at {}, {}, {}", p.0, p.1, p.2).into());
        }
    }
    let mut marks: Marks = merged.into_iter().collect();
    for a in -1..=1 {
        for b in -1..=1 {
            marks.push((
                (x + a, y - 1, z + b),
                (251, if a == 0 && b == 0 { 3 } else { 11 }),
            ));
        }
    }
    marks.push(((x + 1, y, z + 1), (63, 0)));
    Ok(marks)
}
