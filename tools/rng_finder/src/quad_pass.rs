//! Independent hostile spawning cursor, derived from pinned Minecraft call sites.
//! World queries and Gaussian precision policy must be explicit scene data.
use crate::java_random::JavaRandom;

pub trait Scene {
    fn query(&mut self, boundary: &str, pos: [i32;3], species: &str) -> Result<String,String>;
    fn event(&mut self, event: String);
}

fn boolean(reply:String)->Result<bool,String> {
    match reply.as_str() {"true"=>Ok(true),"false"=>Ok(false),_=>Err("scene.invalid_boolean".into())}
}

fn supported_constructor(species:&str)->bool {
    ["Witch","Creeper","Skeleton","Zombie","Spider","Slime"].contains(&species)
}

pub fn slime_chunk_roll(seed:i64,x:i32,z:i32)->(i32,u64,u64,u64) {
    let mixed=seed.wrapping_add(x.wrapping_mul(x).wrapping_mul(4987142) as i64)
        .wrapping_add(x.wrapping_mul(5947611) as i64)
        .wrapping_add((z.wrapping_mul(z) as i64).wrapping_mul(4392871))
        .wrapping_add(z.wrapping_mul(389711) as i64)^987234911;
    let mut random=JavaRandom::new(mixed);let before=random.0;
    let (value,draws)=random.next_int_counted(10,u64::MAX).unwrap();
    (value,before,random.0,draws)
}

pub struct Pass {
    pub world: JavaRandom,
    pub global: JavaRandom,
    pub entities: Vec<u64>,
    pub chunk: usize,
    pub pack: usize,
    pub attempt: usize,
    pub calls: u64,
    pub admissions:u32,
    pub insertions:u32,
    pub native_return:u32,
    pub difficulty:String,
    pub group:Option<i32>,
}

impl Pass {
    pub fn new(world:u64,global:u64)->Self {
        Self {world:JavaRandom(world),global:JavaRandom(global),entities:vec![],chunk:0,pack:0,attempt:0,calls:0,admissions:0,insertions:0,native_return:0,difficulty:"HARD".into(),group:None}
    }
    fn cursor(&self, scene:&mut impl Scene, boundary:&str,pos:[i32;3]) {
        scene.event(format!("{{\"kind\":\"cursor\",\"boundary\":\"{boundary}\",\"chunk_index\":{},\"pack\":{},\"attempt\":{},\"position\":{:?},\"world\":\"{}\",\"global\":\"{}\"}}",self.chunk,self.pack,self.attempt,pos,self.world.0,self.global.0));
    }
    fn int(&mut self,scene:&mut impl Scene,bound:i32)->Result<i32,String> {
        if self.calls>=100000 {return Err("world.raw_draw_budget".into());}
        let before=self.world.0;
        let (value,n)=self.world.next_int_counted(bound,100000-self.calls).ok_or("world.raw_draw_budget")?;
        self.calls+=n;
        scene.event(format!("{{\"kind\":\"rng\",\"owner\":\"world\",\"operation\":\"nextInt\",\"bound\":{bound},\"value\":{value},\"before\":\"{before}\",\"after\":\"{}\",\"raw_draws\":{n}}}",self.world.0));
        Ok(value)
    }
    fn double(&mut self,scene:&mut impl Scene,site:&str)->f64 {
        let before=self.global.0;
        let value=(((self.global.next(26) as u64)<<27)+self.global.next(27) as u64) as f64 / ((1u64<<53) as f64);
        scene.event(format!("{{\"kind\":\"rng\",\"owner\":\"global\",\"operation\":\"nextDouble\",\"site\":\"{site}\",\"bits\":\"{:016x}\",\"before\":\"{before}\",\"after\":\"{}\",\"raw_draws\":2}}",value.to_bits(),self.global.0));
        value
    }
    fn entity_int(&mut self,scene:&mut impl Scene,bound:i32)->i32 {
        let state=self.entities.last_mut().unwrap();let before=*state;let mut rng=JavaRandom(before);
        let (value,draws)=rng.next_int_counted(bound,u64::MAX).unwrap();*state=rng.0;
        scene.event(format!("{{\"kind\":\"rng\",\"owner\":\"entity:{}\",\"operation\":\"nextInt\",\"bound\":{bound},\"value\":{value},\"before\":\"{before}\",\"after\":\"{}\",\"raw_draws\":{draws}}}",self.entities.len()-1,rng.0));
        value
    }
    pub fn construct(&mut self,scene:&mut impl Scene,species:&str,state:u64)->Result<(),String> {
        if !supported_constructor(species) {
            return Err(format!("constructor.{species}.unvalidated"));
        }
        let mut entity=JavaRandom(state);
        // MathHelper.getRandomUUID(Random): two nextLong calls, each two next(32).
        for _ in 0..4 {entity.next(32);}
        if species=="Zombie" {
            entity.next(26);entity.next(27); // applyEntityAttributes: reinforcement chance nextDouble.
        }
        for site in ["EntityLivingBase.randomUnused1","EntityLivingBase.randomUnused2","EntityLivingBase.rotationYaw"] {
            self.double(scene,site);
        }
        self.entities.push(entity.0);
        scene.event(format!("{{\"kind\":\"entity_constructor\",\"species\":\"{species}\",\"ordinal\":{},\"before\":\"{state}\",\"after\":\"{}\",\"uuid_raw_draws\":4,\"attribute_raw_draws\":{}}}",self.entities.len()-1,entity.0,if species=="Zombie" {2}else{0}));
        Ok(())
    }
    pub fn initialize(&mut self,scene:&mut impl Scene,species:&str,entity_pos:[i32;3])->Result<bool,String> {
        self.cursor(scene,"initialization",entity_pos);
        if !supported_constructor(species) {return Err(format!("{species}.onInitialSpawn.subclass.unvalidated"));}
        if species=="Slime" {
            let facts=scene.query("initialization_facts",entity_pos,species)?;
            let parts:Vec<_>=facts.split_whitespace().collect();
            if parts.len()!=2 {return Err("initialization.invalid_facts".into());}
            let f=f32::from_bits(u32::from_str_radix(parts[0],16).map_err(|_|"initialization.invalid_difficulty")?);
            if !f.is_finite() || !(0.0..=1.0).contains(&f) {return Err("initialization.invalid_difficulty".into());}
            let mut power=self.entity_int(scene,3);
            if power<2 && self.entity_float(scene,"Slime.size_gate")<0.5*f {power+=1;}
            let size=1<<power;
            scene.event(format!("{{\"kind\":\"subclass\",\"ordinal\":{},\"species\":\"Slime\",\"child\":false,\"slime_size\":{size}}}",self.entities.len()-1));
        }
        let cache=scene.query("gaussian_cache",entity_pos,species)?;
        let mut rng=JavaRandom(*self.entities.last().unwrap());
        let before=rng.0;
        let mut cache=match cache.as_str() {
            "empty"=>None,
            bits=>Some(f64::from_bits(u64::from_str_radix(bits,16).map_err(|_|"gaussian.cache.invalid")?)),
        };
        let computed=gaussian(&mut rng,&mut cache,|s| {
            let reply=scene.query("gaussian_strict_multiplier",entity_pos,&format!("{:016x}",s.to_bits()))?;
            let bits=u64::from_str_radix(&reply,16).map_err(|_|"gaussian.precision.invalid")?;
            Ok(f64::from_bits(bits))
        });
        *self.entities.last_mut().unwrap()=rng.0;
        let (value,draws)=computed?;
        scene.event(format!("{{\"kind\":\"gaussian\",\"owner\":\"entity:{}\",\"before\":\"{before}\",\"after\":\"{}\",\"bits\":\"{:016x}\",\"bonus_bits\":\"{:016x}\",\"cache_bits\":\"{}\",\"raw_draws\":{draws}}}",self.entities.len()-1,rng.0,value.to_bits(),(value*0.05).to_bits(),cache.map(|v|format!("{:016x}",v.to_bits())).unwrap_or_else(||"empty".into())));
        scene.query("attribute_uuid",entity_pos,species)?;
        scene.event(r#"{"kind":"owner_abstraction","owner":"netty_thread_local_random","site":"AttributeModifier.Random_spawn_bonus.UUID","policy":"fresh_follow_range_noninterference","state":null,"raw_draws":null}"#.into());
        let before=rng.0;let hand=rng.next(24);*self.entities.last_mut().unwrap()=rng.0;
        scene.event(format!("{{\"kind\":\"handedness\",\"owner\":\"entity:{}\",\"before\":\"{before}\",\"after\":\"{}\",\"raw_draws\":1,\"left\":{}}}",self.entities.len()-1,rng.0,(hand as f32 / 16777216.0)<0.05f32));
        self.subclass(scene,species,entity_pos)?;
        self.cursor(scene,"collision_after_initialization",entity_pos);
        return boolean(scene.query("collision_after_initialization",entity_pos,species)?);
    }
    fn entity_float(&mut self,scene:&mut impl Scene,site:&str)->f32 {
        let index=self.entities.len()-1;let before=self.entities[index];let mut r=JavaRandom(before);
        let bits=r.next(24);self.entities[index]=r.0;
        scene.event(format!("{{\"kind\":\"rng\",\"owner\":\"entity:{index}\",\"operation\":\"nextFloat_bits\",\"site\":\"{site}\",\"value\":{bits},\"before\":\"{before}\",\"after\":\"{}\",\"raw_draws\":1}}",r.0));
        bits as f32/16777216.0
    }
    fn entity_double(&mut self,scene:&mut impl Scene,site:&str)->f64 {
        let index=self.entities.len()-1;let before=self.entities[index];let mut r=JavaRandom(before);
        let v=(((r.next(26) as u64)<<27)+r.next(27) as u64) as f64/9007199254740992.0;self.entities[index]=r.0;
        scene.event(format!("{{\"kind\":\"rng\",\"owner\":\"entity:{index}\",\"operation\":\"nextDouble\",\"site\":\"{site}\",\"bits\":\"{:016x}\",\"before\":\"{before}\",\"after\":\"{}\",\"raw_draws\":2}}",v.to_bits(),r.0));v
    }
    fn world_float(&mut self,scene:&mut impl Scene,site:&str)->Result<f32,String> {
        if self.calls>=100000 {return Err("world.raw_draw_budget".into());}
        let before=self.world.0;let bits=self.world.next(24);self.calls+=1;
        scene.event(format!("{{\"kind\":\"rng\",\"owner\":\"world\",\"operation\":\"nextFloat_bits\",\"site\":\"{site}\",\"value\":{bits},\"before\":\"{before}\",\"after\":\"{}\",\"raw_draws\":1}}",self.world.0));Ok(bits as f32/16777216.0)
    }
    fn subclass(&mut self,scene:&mut impl Scene,species:&str,pos:[i32;3])->Result<(),String> {
        if species=="Witch" || species=="Creeper" || species=="Slime" {return Ok(());}
        let reply=scene.query("initialization_facts",pos,species)?;
        let facts:Vec<_>=reply.split_whitespace().collect();
        if facts.len()!=2 {return Err("initialization.invalid_facts".into());}
        let f=f32::from_bits(u32::from_str_radix(facts[0],16).map_err(|_|"initialization.invalid_difficulty")?);
        if !f.is_finite() || !(0.0..=1.0).contains(&f) {return Err("initialization.invalid_difficulty".into());}
        let halloween=facts[1]=="true";let mut child=false;let mut equipment="none";let mut head="none";let mut effect=-1;let mut pickup=false;let mut doors=false;let mut leader=false;
        if species=="Spider" {
            if self.int(scene,100)?==0 {return Err("Spider.onInitialSpawn.skeleton_rider.unvalidated".into());}
            if self.group.is_none() {
                effect=if self.difficulty=="HARD" && self.world_float(scene,"Spider.effect_gate")?<0.1*f {self.int(scene,5)?}else{-1};
                self.group=Some(effect);
            }else{effect=self.group.unwrap();}
        }else{
            if species=="Zombie" {
                pickup=self.entity_float(scene,"Zombie.pickup_loot")<0.55*f;
                if self.group.is_none() {self.group=Some(if self.world_float(scene,"Zombie.group_child")?<0.05 {1}else{0});}
                child=self.group==Some(1);
                if child {
                    if (self.world_float(scene,"Zombie.existing_chicken_gate")? as f64)<0.05 {return Err("Zombie.onInitialSpawn.existing_chicken_query.unvalidated".into());}
                    if (self.world_float(scene,"Zombie.new_chicken_gate")? as f64)<0.05 {return Err("Zombie.onInitialSpawn.new_chicken.unvalidated".into());}
                }
                doors=self.entity_float(scene,"Zombie.break_doors")<f*0.1;
            }
            if self.entity_float(scene,"Living.armor_gate")<0.15*f {return Err(format!("{species}.setEquipmentBasedOnDifficulty.armor.unvalidated"));}
            if species=="Skeleton" {equipment="bow";}
            if species=="Zombie" && self.entity_float(scene,"Zombie.weapon_gate")<if self.difficulty=="HARD" {0.05}else{0.01} {
                equipment=if self.entity_int(scene,3)==0 {"iron_sword"}else{"iron_shovel"};
            }
            if equipment!="none" && self.entity_float(scene,"Living.weapon_enchantment_gate")<0.25*f {return Err(format!("{species}.EnchantmentHelper.addRandomEnchantment.unvalidated"));}
            if species=="Skeleton" {pickup=self.entity_float(scene,"Skeleton.pickup_loot")<0.55*f;}
            if halloween && self.entity_float(scene,"Living.halloween_gate")<0.25 {head=if self.entity_float(scene,"Living.pumpkin_type")<0.1 {"lit_pumpkin"}else{"pumpkin"};}
            if species=="Zombie" {
                let knockback=self.entity_double(scene,"Zombie.knockback_bonus")*0.05000000074505806;
                scene.event(format!("{{\"kind\":\"attribute\",\"owner\":\"entity:{}\",\"attribute\":\"knockback_resistance\",\"amount_bits\":\"{:016x}\",\"operation\":0,\"uuid_owner\":\"netty_thread_local_random\"}}",self.entities.len()-1,knockback.to_bits()));
                scene.query("subclass_attribute_uuid",pos,species)?;
                let range=self.entity_double(scene,"Zombie.follow_range_bonus")*1.5*f as f64;
                if range>1.0 {return Err("Zombie.follow_range_modifier_UUID.collision_policy_unavailable".into());}
                if self.entity_float(scene,"Zombie.leader_gate")<f*0.05 {
                    leader=true;doors=true;
                    let reinforcement=self.entity_double(scene,"Zombie.leader_reinforcements")*0.25+0.5;let health=self.entity_double(scene,"Zombie.leader_health")*3.0+1.0;
                    scene.event(format!("{{\"kind\":\"leader_attributes\",\"reinforcement_bits\":\"{:016x}\",\"health_bits\":\"{:016x}\",\"uuid_owner\":\"netty_thread_local_random\"}}",reinforcement.to_bits(),health.to_bits()));
                }
            }
        }
        let potion=match effect {0|1=>"speed",2=>"strength",3=>"regeneration",4=>"invisibility",_=>"none"};
        let cooldown=if species=="Skeleton" {if self.difficulty=="HARD" {20}else{40}}else{0};
        scene.event(format!("{{\"kind\":\"subclass\",\"ordinal\":{},\"species\":\"{species}\",\"child\":{child},\"equipment\":\"{equipment}\",\"head\":\"{head}\",\"pickup_loot\":{pickup},\"break_doors\":{doors},\"leader\":{leader},\"skeleton_attack_cooldown\":{cooldown},\"spider_effect_draw\":{effect},\"potion\":\"{potion}\",\"group_data\":{}}}",self.entities.len()-1,self.group.map(|v|v.to_string()).unwrap_or_else(||"null".into())));
        Ok(())
    }
    pub fn insert(&mut self,scene:&mut impl Scene,species:&str,pos:[i32;3])->Result<bool,String> {
        let accepted=boolean(scene.query("spawn_entity",pos,species)?)?;
        if accepted {self.insertions+=1;}
        scene.event(format!("{{\"kind\":\"insertion\",\"ordinal\":{},\"species\":\"{species}\",\"position\":{:?},\"accepted\":{accepted},\"prefix_admissions\":{},\"prefix_insertions\":{}}}",self.entities.len()-1,pos,self.admissions,self.insertions));
        Ok(accepted)
    }
    pub fn slime_spawn(&mut self,scene:&mut impl Scene,pos:[i32;3])->Result<bool,String> {
        // This profile is explicitly DEFAULT terrain and Plains, not the swamp/flat branches.
        let seed:i64=scene.query("slime_context",pos,"Slime")?.parse().map_err(|_|"Slime.world_seed.invalid")?;
        if self.difficulty=="PEACEFUL" {return Ok(false);}
        if self.entity_int(scene,10)!=0 {return Ok(false);}
        let x=pos[0].div_euclid(16);let z=pos[2].div_euclid(16);
        let (value,before,after,draws)=slime_chunk_roll(seed,x,z);
        scene.event(format!("{{\"kind\":\"rng\",\"owner\":\"chunk:{x},{z}\",\"operation\":\"nextInt\",\"bound\":10,\"value\":{value},\"before\":\"{before}\",\"after\":\"{after}\",\"raw_draws\":{draws},\"fresh_per_call\":true}}"));
        if value!=0 || pos[1]>=40 {return Ok(false);}
        boolean(scene.query("slime_support",pos,"Slime")?)
    }
    pub fn run(&mut self,scene:&mut impl Scene,chunks:&[[i32;2]],difficulty:&str)->Result<(),String> {
        self.difficulty=difficulty.to_owned();
        self.cursor(scene,"category",[0,0,0]);
        match scene.query("category",[0,0,0],"")?.as_str() {"closed"=>return Ok(()),"open"=>{},_=>return Err("scene.invalid_category".into())}
        'chunks: for (index,chunk) in chunks.iter().enumerate() {
            self.chunk=index;self.pack=0;self.attempt=0;
            self.cursor(scene,"sampler",[chunk[0],0,chunk[1]]);
            let x=chunk[0].wrapping_mul(16).wrapping_add(self.int(scene,16)?);
            let z=chunk[1].wrapping_mul(16).wrapping_add(self.int(scene,16)?);
            let height:i32=scene.query("column_height",[x,0,z],"")?.parse().map_err(|_|"column_height.invalid")?;
            if !(0..=256).contains(&height) {return Err("getRandomChunkPosition.height_fallback.unvalidated".into());}
            let bound=((height+16)/16)*16;
            let y=self.int(scene,bound)?;
            let start=[x,y,z];self.cursor(scene,"sampled_block",start);
            if boolean(scene.query("normal_cube",start,"")?)? {continue;}
            let mut chunk_admissions=0;
            for pack in 0..3 {
                self.pack=pack;self.group=None;
                let mut pos=start;
                let mut selected:Option<String>=None;
                self.cursor(scene,"pack",pos);
                let length=(self.double(scene,"WorldEntitySpawner.pack_length")*4.0).ceil() as usize;
                for attempt in 0..length {
                    self.attempt=attempt;
                    for (axis,bound) in [(0,6),(1,1),(2,6)] {
                        pos[axis]=pos[axis].wrapping_add(self.int(scene,bound)?.wrapping_sub(self.int(scene,bound)?));
                    }
                    self.cursor(scene,"distance",pos);
                    if !boolean(scene.query("distance",pos,"")?)? {continue;}
                    if selected.is_none() {
                        self.cursor(scene,"species",pos);
                        let reply=scene.query("species_list",pos,"")?;
                        let entries:Vec<_>=reply.split_whitespace().collect();
                        if entries.is_empty() {break;}
                        if entries.len()%3!=0 {return Err("species_list.invalid".into());}
                        let mut weights=Vec::new();let mut total=0i32;
                        for row in entries.chunks(3) {
                            let weight:i32=row[2].parse().map_err(|_|"species_list.weight")?;
                            if weight<=0 {return Err("species_list.weight".into());}
                            total=total.checked_add(weight).ok_or("species_list.overflow")?;weights.push(weight);
                        }
                        let mut pick=self.int(scene,total)?;
                        for (entry,weight) in entries.chunks(3).zip(weights) {
                            pick-=weight;
                            if pick<0 {selected=Some(format!("{} {}",entry[0],entry[1]));break;}
                        }
                    }
                    let entry=selected.as_ref().ok_or("species_list.selection")?;
                    let species=entry.split_whitespace().nth(1).ok_or("species_list.identity")?;
                    self.cursor(scene,"membership",pos);
                    if !boolean(scene.query("membership",pos,entry)?)? {continue;}
                    self.cursor(scene,"placement",pos);
                    if !boolean(scene.query("placement",pos,entry)?)? {continue;}
                    self.cursor(scene,"construction",pos);
                    if !supported_constructor(species) {return Err(format!("constructor.{species}.unvalidated"));}
                    let state:u64=scene.query("entity_state",pos,species)?.parse().map_err(|_|"Entity.rand.entry_state.unavailable")?;
                    if state>((1<<48)-1) {return Err("Entity.rand.entry_state.invalid".into());}
                    self.construct(scene,species,state)?;
                    if self.calls>=100000 {return Err("world.raw_draw_budget".into());}
                    let before=self.world.0;let yaw=self.world.next(24);self.calls+=1;
                    scene.event(format!("{{\"kind\":\"rng\",\"owner\":\"world\",\"operation\":\"nextFloat_bits\",\"value\":{yaw},\"before\":\"{before}\",\"after\":\"{}\",\"raw_draws\":1}}",self.world.0));
                    let entity_pos=[((pos[0] as f32)+0.5).floor() as i32,pos[1],((pos[2] as f32)+0.5).floor() as i32];
                    self.cursor(scene,"difficulty",entity_pos);
                    if species=="Slime" {
                        if !self.slime_spawn(scene,entity_pos)? {self.native_return+=chunk_admissions;continue;}
                    }else{
                    if difficulty=="PEACEFUL" {self.native_return+=chunk_admissions;continue;}
                    self.cursor(scene,"light",entity_pos);
                    let sky:i32=scene.query("sky_light",entity_pos,species)?.parse().map_err(|_|"light.invalid_sky")?;
                    let before=*self.entities.last().unwrap();
                    let passed=if sky>self.entity_int(scene,32) {false}else{
                        let neighbor:i32=scene.query("neighbor_light",entity_pos,species)?.parse().map_err(|_|"light.invalid_neighbor")?;
                        neighbor<=self.entity_int(scene,8)
                    };
                    scene.event(format!("{{\"kind\":\"entity_light\",\"ordinal\":{},\"before\":\"{before}\",\"after\":\"{}\",\"passed\":{passed}}}",self.entities.len()-1,self.entities.last().unwrap()));
                    if !passed {self.native_return+=chunk_admissions;continue;}
                    self.cursor(scene,"living_support",entity_pos);
                    if !boolean(scene.query("living_support",entity_pos,species)?)? {self.native_return+=chunk_admissions;continue;}
                    }
                    self.cursor(scene,"collision_before_initialization",entity_pos);
                    if !boolean(scene.query("collision",entity_pos,species)?)? {self.native_return+=chunk_admissions;continue;}
                    let clear=self.initialize(scene,species,entity_pos)?;
                    if clear {
                        chunk_admissions+=1;self.admissions+=1;
                        self.insert(scene,species,entity_pos)?;
                    }
                    if chunk_admissions>=4 {
                        self.cursor(scene,"chunk_admission_limit",entity_pos);
                        continue 'chunks;
                    }
                    self.native_return+=chunk_admissions;
                }
            }
        }
        self.cursor(scene,if self.admissions==0 {"complete_no_insertion_path"}else{"complete_supported_prefix"},[0,0,0]);
        Ok(())
    }
}

/// JDK polar rejection/cache algorithm. StrictMath multiplier comes from pinned Java8.
/// Arithmetic is binary64 without contraction; no platform ln approximation is used.
pub fn gaussian(rng:&mut JavaRandom,cache:&mut Option<f64>,mut multiplier:impl FnMut(f64)->Result<f64,String>)->Result<(f64,u64),String> {
    if let Some(value)=cache.take() {return Ok((value,0));}
    let mut draws=0;
    loop {
        if draws>=100000 {return Err("gaussian.raw_draw_budget".into());}
        let mut double=|| (((rng.next(26) as u64)<<27)+rng.next(27) as u64) as f64 / 9007199254740992.0;
        let v1=2.0*double()-1.0;let v2=2.0*double()-1.0;
        draws+=4;
        let s=v1*v1+v2*v2;
        if s>=1.0 || s==0.0 {continue;}
        let m=multiplier(s)?;
        if !m.is_finite() || m<=0.0 {return Err("gaussian.precision.invalid".into());}
        *cache=Some(v2*m);return Ok((v1*m,draws));
    }
}
