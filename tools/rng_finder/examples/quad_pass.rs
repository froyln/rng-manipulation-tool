#[allow(dead_code)]
#[path="../src/java_random.rs"] mod java_random;
#[path="../src/quad_pass.rs"] mod quad_pass;
use std::io::{self,Write};
use quad_pass::{Pass,Scene};

struct Protocol {input:io::Stdin}
impl Scene for Protocol {
    fn event(&mut self,event:String) {println!("{event}");io::stdout().flush().unwrap();}
    fn query(&mut self,boundary:&str,pos:[i32;3],species:&str)->Result<String,String> {
        self.event(format!("{{\"kind\":\"query\",\"boundary\":\"{boundary}\",\"position\":{:?},\"species\":\"{species}\"}}",pos));
        let mut line=String::new();
        if self.input.read_line(&mut line).map_err(|_|"scene.transport")?==0 {return Err("scene.transport_eof".into());}
        let line=line.trim_end();
        if line.starts_with("unavailable:") {Err(line.into())} else {Ok(line.into())}
    }
}
fn main() {
    let mut protocol=Protocol {input:io::stdin()};let mut header=String::new();protocol.input.read_line(&mut header).unwrap();
    let a:Vec<_>=header.split_whitespace().collect();assert!(a.len()>=4);
    if a[0]=="slime_chunk_fixture" {
        let (value,before,after,draws)=quad_pass::slime_chunk_roll(a[1].parse().unwrap(),a[2].parse().unwrap(),a[3].parse().unwrap());
        println!("{{\"kind\":\"slime_chunk_fixture\",\"value\":{value},\"before\":\"{before}\",\"after\":\"{after}\",\"draws\":{draws}}}");return;
    }
    if a[0]=="slime_spawn_fixture" {
        let mut pass=Pass::new(0,0);pass.entities.push(a[1].parse().unwrap());pass.difficulty=a[5].into();
        let pos=[a[2].parse().unwrap(),a[3].parse().unwrap(),a[4].parse().unwrap()];
        let result=pass.slime_spawn(&mut protocol,pos);
        let (passed,reason)=match result {Ok(value)=>(value,String::new()),Err(reason)=>(false,reason)};
        println!("{{\"kind\":\"slime_spawn_fixture\",\"passed\":{passed},\"state\":\"{}\",\"world\":\"{}\",\"reason\":\"{reason}\"}}",pass.entities[0],pass.world.0);return;
    }
    if a[0]=="subclass_fixture" {
        let mut pass=Pass::new(a[6].parse().unwrap(),0);pass.entities.push(a[1].parse().unwrap());
        pass.group=if a[7]=="null" {None}else{Some(a[7].parse().unwrap())};pass.difficulty=a[8].into();
        let pos=[a[3].parse().unwrap(),a[4].parse().unwrap(),a[5].parse().unwrap()];
        let reason=pass.initialize(&mut protocol,a[2],pos).err().unwrap_or_default();
        println!("{{\"kind\":\"subclass_fixture\",\"state\":\"{}\",\"world\":\"{}\",\"group\":{},\"reason\":\"{reason}\"}}",pass.entities[0],pass.world.0,pass.group.map(|v|v.to_string()).unwrap_or_else(||"null".into()));return;
    }
    if a[0]=="lifecycle_fixture" {
        let mut pass=Pass::new(0,0);pass.entities.push(a[1].parse().unwrap());
        let pos=[a[3].parse().unwrap(),a[4].parse().unwrap(),a[5].parse().unwrap()];
        if pass.initialize(&mut protocol,a[2],pos).unwrap() {pass.admissions+=1;pass.insert(&mut protocol,a[2],pos).unwrap();}
        println!("{{\"kind\":\"fixture\",\"state\":\"{}\",\"insertions\":{}}}",pass.entities[0],pass.insertions);return;
    }
    if a[0]=="gaussian_fixture" {
        let mut rng=java_random::JavaRandom(a[1].parse().unwrap());
        let mut cache=if a[2]=="empty" {None}else{Some(f64::from_bits(u64::from_str_radix(a[2],16).unwrap()))};
        let (value,draws)=quad_pass::gaussian(&mut rng,&mut cache,|s| {
            Ok(f64::from_bits(u64::from_str_radix(&protocol.query("gaussian_strict_multiplier",[0,0,0],&format!("{:016x}",s.to_bits()))?,16).unwrap()))
        }).unwrap();
        println!("{{\"kind\":\"fixture\",\"bits\":\"{:016x}\",\"state\":\"{}\",\"draws\":{draws},\"cache\":\"{}\"}}",value.to_bits(),rng.0,cache.map(|v|format!("{:016x}",v.to_bits())).unwrap_or_else(||"empty".into()));return;
    }
    if a[0]=="constructor_fixture" {
        let mut pass=Pass::new(a[1].parse().unwrap(),a[2].parse().unwrap());
        pass.construct(&mut protocol,a[3],a[4].parse().unwrap()).unwrap();
        println!("{{\"kind\":\"constructor_fixture\",\"entity_state\":\"{}\",\"global\":\"{}\"}}",pass.entities[0],pass.global.0);
        return;
    }
    let mut pass=Pass::new(a[0].parse().unwrap(),a[1].parse().unwrap());
    let count:usize=a[3].parse().unwrap();assert!(count<=225);
    let mut chunks=Vec::new();
    for _ in 0..count {let mut line=String::new();protocol.input.read_line(&mut line).unwrap();let p:Vec<i32>=line.split_whitespace().map(|s|s.parse().unwrap()).collect();assert_eq!(p.len(),2);chunks.push([p[0],p[1]]);}
    let result=pass.run(&mut protocol,&chunks,a[2]);
    let reason=result.err().unwrap_or_default().replace('"',"'");
    println!("{{\"kind\":\"done\",\"status\":\"{}\",\"reason\":\"{reason}\",\"world\":\"{}\",\"global\":\"{}\",\"entity_states\":{:?},\"prefix_admissions\":{},\"prefix_insertions\":{},\"prefix_native_return_accumulator\":{}}}",if reason.is_empty(){if pass.admissions==0 {"complete_no_insertion_path"}else{"complete_supported_prefix"}}else{"unavailable"},pass.world.0,pass.global.0,pass.entities.iter().map(|s|s.to_string()).collect::<Vec<_>>(),pass.admissions,pass.insertions,pass.native_return);
}
