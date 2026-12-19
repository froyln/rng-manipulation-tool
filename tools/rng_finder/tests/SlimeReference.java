import java.util.*;
import net.minecraft.entity.monster.EntitySlime;
import net.minecraft.entity.EnumCreatureType;
import net.minecraft.init.*;
import net.minecraft.world.*;
import net.minecraft.world.biome.Biome;
import net.minecraft.world.chunk.Chunk;

/** Execute pinned native Chunk and Slime methods; entity RNG remains separate. */
public class SlimeReference {
 private static final java.io.PrintStream OUT=System.out,ERR=System.err;
 public static void main(String[] args) throws Exception {
  try {run();} catch(Throwable error){error.printStackTrace(ERR);System.exit(1);}
 }
 static void run() throws Exception {
  Bootstrap.register();
  long[] seeds={0,12345,7480190280633614536L,Long.MIN_VALUE,Long.MAX_VALUE};
  int[][] coords={{0,0},{-1,-1},{-316,-101},{1812500,-1812500},{-1812500,1812500}};
  for(long seed:seeds){
   MobRoofProbe.RoofWorld world=new MobRoofProbe.RoofWorld(seed);
   for(int[] c:coords){
    Chunk chunk=new Chunk(world,c[0],c[1]);
    OUT.println("chunk "+seed+" "+c[0]+" "+c[1]+" "+chunk.getRandomWithSeed(987234911L).nextInt(10));
   }
  }
  java.util.List<Biome.SpawnListEntry> list=Biomes.PLAINS.getSpawnableList(EnumCreatureType.MONSTER);
  if(net.minecraft.util.WeightedRandom.getTotalWeight(list)!=515)throw new AssertionError("Normal list total");
  for(int n=0;n<515;n++)if((net.minecraft.util.WeightedRandom.getRandomItem(list,n).entityClass==EntitySlime.class)!=(n>=400&&n<500))throw new AssertionError("Slime weight interval");
  if(!TerrainScan.normalMobList(Biomes.PLAINS.getSpawnableList(EnumCreatureType.MONSTER)) || TerrainScan.normalMobList(Biomes.SWAMPLAND.getSpawnableList(EnumCreatureType.MONSTER)) || TerrainScan.normalMobList(Biomes.DESERT.getSpawnableList(EnumCreatureType.MONSTER)))throw new AssertionError("Biome variant list boundary");
  net.minecraft.world.biome.BiomeProvider provider=new net.minecraft.world.biome.BiomeProvider(new net.minecraft.world.storage.WorldInfo(new WorldSettings(12345,GameType.SURVIVAL,true,false,WorldType.DEFAULT),"biome-reference"));
  for(Biome wanted:new Biome[]{Biomes.PLAINS,Biomes.SWAMPLAND}){
   boolean found=false;
   outer:for(int bx=-2048;bx<=2048;bx+=64)for(int bz=-2048;bz<=2048;bz+=64){
    if(provider.getBiome(new net.minecraft.util.math.BlockPos(bx,30,bz))==wanted){OUT.println("biome "+(wanted==Biomes.PLAINS?"plains":"swamp")+" "+bx+" "+bz);found=true;break outer;}
   }
   if(!found)throw new AssertionError("Biome fixture not found");
  }
  MobRoofProbe.RoofWorld world=new MobRoofProbe.RoofWorld();
  EntitySlime slime=new EntitySlime(world);
  java.lang.reflect.Method size=EntitySlime.class.getDeclaredMethod("setSlimeSize",int.class,boolean.class);size.setAccessible(true);
  for(int n:new int[]{1,2,4}){size.invoke(slime,n,true);if(Math.abs(slime.width-0.51000005F*n)>0.00001)throw new AssertionError("Size body");}
  {
  long reset=12345L-4L*341873128712L-132897987541L+10387319L;
  Random reference=new Random(reset);
  for(int n=0;n<4;n++)reference.nextInt();
  int x=-316*16+reference.nextInt(16),z=-101*16+reference.nextInt(16),y=reference.nextInt(64);
  int dx=reference.nextInt(6)-reference.nextInt(6);reference.nextInt(1);reference.nextInt(1);
  int dz=reference.nextInt(6)-reference.nextInt(6),weight=reference.nextInt(515);
  if(x+dx!=-5049||y!=26||z+dz!=-1610||weight<400||weight>=500)throw new AssertionError("Slime candidate prefix");
  Chunk sampledChunk=new Chunk(world,-316,-101);world.chunks.put(net.minecraft.util.math.ChunkPos.asLong(-316,-101),sampledChunk);
  sampledChunk.setBlockState(new net.minecraft.util.math.BlockPos(x,62,z),Blocks.STONE.getDefaultState());sampledChunk.generateSkylightMap();
  world.rand.setSeed(reset);for(int n=0;n<4;n++)world.rand.nextInt();
  java.lang.reflect.Method sample=WorldEntitySpawner.class.getDeclaredMethod("getRandomChunkPosition",World.class,int.class,int.class);sample.setAccessible(true);
  net.minecraft.util.math.BlockPos sampled=(net.minecraft.util.math.BlockPos)sample.invoke(null,world,-316,-101);
  if(!sampled.equals(new net.minecraft.util.math.BlockPos(x,y,z)))throw new AssertionError("Native candidate position");
  // Spawn eligibility and initialization use Entity.rand; World.rand must remain unchanged.
  world.rand.setSeed(999);long expected=new Random(999).nextLong();
  slime.onInitialSpawn(new DifficultyInstance(EnumDifficulty.HARD,6000,0,0),null);
  if(world.rand.nextLong()!=expected)throw new AssertionError("Size changed World.rand");
  }
  int yesX=0,yesZ=0,noX=0,noZ=0;
  outer:for(int x=-4;x<=4;x++)for(int z=-4;z<=4;z++)if(new Chunk(world,x,z).getRandomWithSeed(987234911L).nextInt(10)==0){yesX=x;yesZ=z;break outer;}
  outer:for(int x=-4;x<=4;x++)for(int z=-4;z<=4;z++)if(new Chunk(world,x,z).getRandomWithSeed(987234911L).nextInt(10)!=0){noX=x;noZ=z;break outer;}
  int passes=0,misses=0;
  for(int n=0;n<100;n++){
   slime.getRNG().setSeed(n);slime.setLocationAndAngles(yesX*16+.5,39,yesZ*16+.5,0,0);
   if(slime.getCanSpawnHere())passes++;else misses++;
   slime.getRNG().setSeed(n);slime.setLocationAndAngles(yesX*16+.5,40,yesZ*16+.5,0,0);
   if(slime.getCanSpawnHere())throw new AssertionError("Y40 accepted");
   slime.getRNG().setSeed(n);slime.setLocationAndAngles(noX*16+.5,39,noZ*16+.5,0,0);
   if(slime.getCanSpawnHere())throw new AssertionError("Non-slime chunk accepted");
  }
  if(passes==0||misses==0)throw new AssertionError("Entity RNG gate not exercised");
  world.getWorldInfo().setDifficulty(EnumDifficulty.PEACEFUL);
  slime.setLocationAndAngles(yesX*16+.5,39,yesZ*16+.5,0,0);
  for(int n=0;n<100;n++){slime.getRNG().setSeed(n);if(slime.getCanSpawnHere())throw new AssertionError("Peaceful accepted");}
  OUT.println("native slime: normal weight400..499/515; sizes1/2/4; Y39/40, chunk and Peaceful gates; entity gate "+passes+"/100 passes, "+misses+"/100 misses");
 }
}
