//! Bounded arithmetic engine; no native gate, birth or full-pass prediction.
#[allow(dead_code)]
#[path = "../src/java_random.rs"]
mod java_random;
use java_random::{JavaRandom, MASK};
use std::io::{self, Read};

fn integer<T: std::str::FromStr>(s: &str) -> Result<T, &'static str> {
    s.parse().map_err(|_| "invalid integer")
}
fn calculate(line: &str, remaining: &mut u64) -> Result<String, &'static str> {
    let a: Vec<&str> = line.split_whitespace().collect();
    if a.is_empty() { return Err("empty operation"); }
    if a[0] == "seed" {
        if a.len()!=2 { return Err("seed arity"); }
        let rng=JavaRandom::new(integer(a[1])?);
        return Ok(format!("{{\"state_before\":null,\"state_after\":\"{}\",\"raw_draws\":0,\"rejections\":0,\"calls\":[],\"value\":\"{}\"}}",rng.0,rng.0));
    }
    if a[0] == "supplied" {
        if a.len()!=2 { return Err("supplied arity"); }
        let bits: u64=integer(a[1])?; let value=f64::from_bits(bits);
        if !value.is_finite() || bits>>63!=0 || !(0.0..1.0).contains(&value) {return Err("invalid double");}
        return Ok(format!("{{\"state_before\":null,\"state_after\":null,\"raw_draws\":0,\"rejections\":0,\"calls\":[],\"double_bits\":\"{:016x}\",\"value\":{}}}",bits,(value*4.0).ceil() as u32));
    }
    if a.len()<2 { return Err("missing state"); }
    let before: u64=integer(a[1])?; if before>MASK {return Err("invalid state");}
    let mut rng=JavaRandom(before); let mut calls=Vec::new(); let mut draws=0; let mut rejections=0;
    let mut bounded=|rng:&mut JavaRandom,bound:i32| -> Result<i32,&'static str> {
        if bound<=0 {return Err("invalid bound");}
        match rng.next_int_counted(bound,*remaining) {
            Some((value,n))=>{*remaining-=n; draws+=n; rejections+=n-1; calls.push(format!("[{}, {}, {}]",bound,value,n)); Ok(value)},
            None=>Err("unavailable:raw_draw_budget"),
        }
    };
    let extra=match a[0] {
        "int"=>{if a.len()!=3{return Err("int arity");} format!("\"value\":{}",bounded(&mut rng,integer(a[2])?)?)},
        "chunk"=>{
            if a.len()!=261{return Err("chunk arity");}
            let x:i32=integer(a[2])?;let z:i32=integer(a[3])?;let top:i32=integer(a[4])?;
            if !(0..=240).contains(&top)||top%16!=0{return Err("invalid segment");}
            let heights:Vec<i32>=a[5..].iter().map(|s|integer(s)).collect::<Result<_,_>>()?;
            if heights.iter().any(|h|!(0..=256).contains(h)){return Err("invalid height");}
            let dx=bounded(&mut rng,16)?; let dz=bounded(&mut rng,16)?;
            let bound=((heights[(dz*16+dx) as usize]+1+15)/16)*16;
            if bound<=0{return Err("unavailable:height_fallback");}
            let y=bounded(&mut rng,bound)?;
            format!("\"value\":[{},{},{}],\"y_bound\":{}",x.wrapping_mul(16).wrapping_add(dx),y,z.wrapping_mul(16).wrapping_add(dz),bound)
        },
        "walk"=>{
            if a.len()!=5{return Err("walk arity");}
            let mut position=[integer::<i32>(a[2])?,integer::<i32>(a[3])?,integer::<i32>(a[4])?];
            for (axis,bound) in [(0,6),(1,1),(2,6)] {
                let delta=bounded(&mut rng,bound)?-bounded(&mut rng,bound)?;
                position[axis]=position[axis].wrapping_add(delta);
            }
            format!("\"value\":{:?}",position)
        },
        "bits"|"unbounded"|"pack"=>{
            let bits=if a[0]=="bits" {if a.len()!=3{return Err("bits arity");} integer::<u32>(a[2])?} else {if a.len()!=2{return Err("operation arity");}32};
            if !(1..=32).contains(&bits){return Err("invalid bits");}
            let n=if a[0]=="pack" {2} else {1};
            if *remaining<n {return Err("unavailable:raw_draw_budget");}
            *remaining-=n; draws=n;
            match a[0] {
                "bits"=>format!("\"value\":{}",rng.next(bits)),
                "unbounded"=>format!("\"value\":{}",rng.next_int_unbounded()),
                _=>{let value=(((rng.next(26) as u64)<<27)+rng.next(27) as u64) as f64 / ((1u64<<53) as f64);
                    format!("\"double_bits\":\"{:016x}\",\"value\":{}",value.to_bits(),(value*4.0).ceil() as u32)},
            }
        },
        _=>return Err("unknown operation"),
    };
    Ok(format!("{{\"state_before\":\"{}\",\"state_after\":\"{}\",\"raw_draws\":{},\"rejections\":{},\"calls\":[{}],{}}}",before,rng.0,draws,rejections,calls.join(","),extra))
}
fn main() {
    let mut input=String::new();
    if io::stdin().take(4*1024*1024+1).read_to_string(&mut input).is_err()||input.len()>4*1024*1024 {println!("{{\"error\":\"invalid input size\"}}");return;}
    let mut lines=input.lines();
    let mut budget=match lines.next().and_then(|s|s.parse::<u64>().ok()) {Some(n) if n>0&&n<=100000=>n,_=>{println!("{{\"error\":\"invalid budget\"}}");return;}};
    for (index,line) in lines.enumerate() {
        if index>=1000 {println!("{{\"error\":\"event limit\"}}");break;}
        match calculate(line,&mut budget) {Ok(value)=>println!("{}",value),Err(error)=>{println!("{{\"error\":\"{}\"}}",error);break;}}
    }
}
#[cfg(test)] mod tests {
    use super::*;
    #[test] fn jdk_vectors_and_budget() {
        let mut r=JavaRandom::new(0);assert_eq!(r.next_int_unbounded(),-1155484576);assert_eq!(r.next_int_unbounded(),-723955400);
        let mut r=JavaRandom::new(0);assert_eq!(r.next_int(1000),360);
        let mut r=JavaRandom(0);let before=r.0;assert_eq!(r.next_int_counted(1,0),None);assert_eq!(r.0,before);
        assert_eq!(r.next_int_counted(1,1),Some((0,1)));
        assert!(calculate("int 281474976710656 1",&mut 10).is_err());
        assert!(calculate("int 0 0",&mut 10).is_err());
    }
}
