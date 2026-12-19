import java.io.*;
import java.util.*;
import net.minecraft.entity.*;
import net.minecraft.entity.monster.*;
import net.minecraft.init.*;
import net.minecraft.util.WeightedRandom;
import net.minecraft.util.math.*;
import net.minecraft.world.biome.Biome;
import net.minecraft.world.chunk.Chunk;

/** Conditional first-chunk reference using native spawning gates and initialization. */
public class MobPackProbe {
 private static final PrintStream OUT=System.out,ERR=System.err;
 public static void main(String[] args) {
  try {run(args);} catch(Throwable e){e.printStackTrace(ERR);System.exit(1);}
 }
 static void run(String[] args) throws Exception {
  Bootstrap.register();MobRoofProbe.RoofWorld world=new MobRoofProbe.RoofWorld();
  for(int x=-48;x<=48;x++)for(int z=-48;z<=48;z++){
   world.setBlockState(new BlockPos(x,63,z),Blocks.STONE.getDefaultState(),2);
   world.setBlockState(new BlockPos(x,67,z),Blocks.STONE_SLAB.getDefaultState(),2);
  }
  for(Chunk c:world.chunks.values())c.generateSkylightMap();
  for(int pass=0;pass<2;pass++)for(int x=-24;x<=24;x++)for(int z=-24;z<=24;z++)for(int y=64;y<=66;y++)world.checkLight(new BlockPos(x,y,z));
  if(world.getDifficultyForLocation(new BlockPos(0,64,0)).getClampedAdditionalDifficulty()!=0.125F)throw new AssertionError("Fresh Hard difficulty");
  List<Biome.SpawnListEntry> list=Biomes.PLAINS.getSpawnableList(EnumCreatureType.MONSTER);
  try(BufferedReader in=new BufferedReader(new FileReader(args[0]))){
   String line;
   while((line=in.readLine())!=null){
    String[] p=line.split("\\s+");int index=0;
    String id=p[index++],target=p[index++];long seed=Long.parseLong(p[index++]);int rx=Integer.parseInt(p[index++]),rz=Integer.parseInt(p[index++]),bound=Integer.parseInt(p[index++]);
    int px=Integer.parseInt(p[index++]),pz=Integer.parseInt(p[index++]);
    Set<String> floors=new HashSet<>();
    for(int n=0;n<4;n++)floors.add(p[index++]+","+p[index++]);
    int total=0;
    for(int a=1;a<=4;a++)for(int b=1;b<=4;b++)for(int d=1;d<=4;d++){
     for(Entity e:new ArrayList<Entity>(world.loadedEntityList))world.removeEntityDangerously(e);
     world.rand.setSeed(seed+rx*341873128712L+rz*132897987541L+10387319L);
     for(int n=0;n<4;n++)world.rand.nextInt(60);
     world.rand.nextInt(16);world.rand.nextInt(16);world.rand.nextInt(bound);
     int spawned=0;
     packs:for(int length:new int[]{a,b,d}){
      int x=0,z=0;Biome.SpawnListEntry entry=null;IEntityLivingData data=null;
      for(int n=0;n<length;n++){
       x+=world.rand.nextInt(6)-world.rand.nextInt(6);world.rand.nextInt(1);world.rand.nextInt(1);z+=world.rand.nextInt(6)-world.rand.nextInt(6);
       long dx=x-px,dz=z-pz;if(dx*dx+dz*dz+1<576)continue;
       if(entry==null)entry=WeightedRandom.getRandomItem(world.rand,list);
       if(!floors.contains(x+","+z))continue;
       EntityLiving e=entry.entityClass.getConstructor(net.minecraft.world.World.class).newInstance(world);
       e.setLocationAndAngles(x+.5,64,z+.5,world.rand.nextFloat()*360,0);
       if(e.getCanSpawnHere()&&e.isNotColliding()){
        data=e.onInitialSpawn(world.getDifficultyForLocation(e.getPosition()),data);
        if(e.isNotColliding()){
         if(!world.spawnEntity(e))throw new AssertionError("Fixture spawn failed");
         spawned++;
         if(e.getClass().getSimpleName().equals("Entity"+Character.toUpperCase(target.charAt(0))+target.substring(1)))total++;
        }else e.setDead();
        if(spawned>=e.getMaxSpawnedInChunk())break packs;
       }
      }
     }
    }
    OUT.println(id+" "+total);
   }
  }
 }
}
