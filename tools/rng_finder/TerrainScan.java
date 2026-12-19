import java.io.*;
import java.lang.reflect.Field;
import java.util.*;
import it.unimi.dsi.fastutil.longs.Long2ObjectMap;
import net.minecraft.init.Bootstrap;
import net.minecraft.world.*;
import net.minecraft.world.storage.*;
import net.minecraft.world.chunk.*;
import net.minecraft.world.gen.*;
import net.minecraft.world.gen.structure.*;
import net.minecraft.profiler.Profiler;
import net.minecraft.util.math.BlockPos;

public class TerrainScan extends World {
    static boolean fullArrayMode = false;
    static final List<String> fullArrayRequests = new ArrayList<>();
    TerrainScan(long seed) {
        super(null, new WorldInfo(new WorldSettings(seed, GameType.SURVIVAL, true, false, WorldType.DEFAULT), "probe"), new WorldProviderSurface(), new Profiler(), false);
        this.provider.setWorld(this);
        this.mapStorage = new MapStorage(null);
        if (fullArrayMode) this.chunkProvider = createChunkProvider();
    }

    protected IChunkProvider createChunkProvider() {
        if (!fullArrayMode) return null;
        return (IChunkProvider)java.lang.reflect.Proxy.newProxyInstance(IChunkProvider.class.getClassLoader(), new Class<?>[] {IChunkProvider.class}, (proxy, method, args) -> {
            fullArrayRequests.add("provider:" + method.getName() + ":" + Arrays.toString(args));
            System.err.println(fullArrayRequests.get(fullArrayRequests.size()-1));
            throw new UnsupportedOperationException("Unexpected chunk-provider request; no extra chunks generated");
        });
    }
    protected boolean isChunkLoaded(int x, int z, boolean allowEmpty) {
        if (fullArrayMode) fullArrayRequests.add("loaded:" + x + ":" + z + ":" + allowEmpty);
        return false;
    }

    private static List<int[]> readPoints(DataInputStream in) throws IOException {
        List<int[]> points = new ArrayList<>();
        while (in.available() > 0) points.add(new int[] {in.readInt(), in.readInt(), in.readInt()});
        return points;
    }

    private static void writeStructures(DataOutputStream out, ChunkGeneratorOverworld generator) throws Exception {
        List<String> structures = new ArrayList<>();
        for (String fieldName : new String[] {"villageGenerator", "strongholdGenerator", "mineshaftGenerator", "scatteredFeatureGenerator", "oceanMonumentGenerator", "woodlandMansionGenerator"}) {
            Field generatorField = ChunkGeneratorOverworld.class.getDeclaredField(fieldName);
            generatorField.setAccessible(true);
            MapGenStructure map = (MapGenStructure)generatorField.get(generator);
            Field startsField = MapGenStructure.class.getDeclaredField("structureMap");
            startsField.setAccessible(true);
            Long2ObjectMap<?> starts = (Long2ObjectMap<?>)startsField.get(map);
            for (Object value : starts.values()) {
                StructureStart start = (StructureStart)value;
                if (!start.isSizeableStructure()) continue;
                StructureBoundingBox box = start.getBoundingBox();
                structures.add(map.getStructureName() + "\t" + box.minX + "\t" + box.minY + "\t" + box.minZ + "\t" + box.maxX + "\t" + box.maxY + "\t" + box.maxZ);
            }
        }
        out.writeInt(structures.size());
        for (String line : structures) out.writeUTF(line);
    }

    private static boolean insideStructure(ChunkGeneratorOverworld generator, int[] p) throws Exception {
        for (String fieldName : new String[] {"villageGenerator", "strongholdGenerator", "mineshaftGenerator", "scatteredFeatureGenerator", "oceanMonumentGenerator", "woodlandMansionGenerator"}) {
            Field generatorField = ChunkGeneratorOverworld.class.getDeclaredField(fieldName);
            generatorField.setAccessible(true);
            MapGenStructure map = (MapGenStructure)generatorField.get(generator);
            Field startsField = MapGenStructure.class.getDeclaredField("structureMap");
            startsField.setAccessible(true);
            Long2ObjectMap<?> starts = (Long2ObjectMap<?>)startsField.get(map);
            for (Object value : starts.values()) {
                StructureBoundingBox b = ((StructureStart)value).getBoundingBox();
                if (p[0] >= b.minX && p[0] <= b.maxX && p[1] >= b.minY && p[1] <= b.maxY && p[2] >= b.minZ && p[2] <= b.maxZ) return true;
            }
        }
        return false;
    }

    static boolean normalMobList(java.util.List<net.minecraft.world.biome.Biome.SpawnListEntry> list) {
        java.util.List<net.minecraft.world.biome.Biome.SpawnListEntry> expected = net.minecraft.init.Biomes.PLAINS.getSpawnableList(net.minecraft.entity.EnumCreatureType.MONSTER);
        if (net.minecraft.util.WeightedRandom.getTotalWeight(list) != 515) return false;
        for (int weight = 0; weight < 515; weight++) {
            if (net.minecraft.util.WeightedRandom.getRandomItem(list, weight).entityClass !=
                net.minecraft.util.WeightedRandom.getRandomItem(expected, weight).entityClass) return false;
        }
        return true;
    }

    public static void main(String[] args) throws Exception {
        Bootstrap.register();
        if (args.length == 1 && args[0].equals("--session")) {
            BufferedReader requests = new BufferedReader(new InputStreamReader(System.in, "UTF-8"));
            String request;
            while ((request = requests.readLine()) != null) {
                try {
                    scan(request.split("\t", -1));
                    System.out.println("RNG_TERRAIN_DONE_OK");
                } catch (Exception error) {
                    error.printStackTrace(System.err);
                    System.out.println("RNG_TERRAIN_DONE_ERROR");
                }
                System.out.flush();
            }
            return;
        }
        scan(args);
    }

    // Each request retains the original independent world, generator and draw order.
    private static void scan(String[] args) throws Exception {
        if (args[0].equals("--fullarrays-s2")) {
            Class.forName("ScanS2Candidate").getMethod("run", String.class, String.class).invoke(null, args[1], args[2]);
            return;
        }
        if (args[0].equals("--inventory")) {
            inventory(Long.parseLong(args[1]), args[2], args[3]);
            return;
        }
        long seed = Long.parseLong(args[0]);
        List<int[]> points;
        try (DataInputStream in = new DataInputStream(new BufferedInputStream(new FileInputStream(args[1])))) { points = readPoints(in); }
        TerrainScan world = new TerrainScan(seed);
        ChunkGeneratorOverworld generator = new ChunkGeneratorOverworld(world, seed, true, "");
        Map<Long, List<Integer>> byChunk = new TreeMap<>();
        for (int i = 0; i < points.size(); ++i) {
            int[] p = points.get(i);
            long key = (((long)Math.floorDiv(p[0], 16)) << 32) ^ (Math.floorDiv(p[2], 16) & 0xffffffffL);
            byChunk.computeIfAbsent(key, unused -> new ArrayList<>()).add(i);
        }
        byte[] blockIds = new byte[points.size()];
        int clearanceLimit = args.length == 5 ? Integer.parseInt(args[4]) : 0;
        int terrainHits = 0;
        int firstTerrainHit = -1;
        int terrainHitId = 0;
        for (Map.Entry<Long, List<Integer>> entry : byChunk.entrySet()) {
            long key = entry.getKey();
            Chunk chunk = generator.generateChunk((int)(key >> 32), (int)key);
            for (int i : entry.getValue()) {
                int[] p = points.get(i);
                if (p[1] < 0 || p[1] > 255) { blockIds[i] = (byte)255; continue; }
                int id = net.minecraft.block.Block.getIdFromBlock(chunk.getBlockState(new BlockPos(Math.floorMod(p[0],16), p[1], Math.floorMod(p[2],16))).getBlock());
                blockIds[i] = (byte)id;
                if (id != 0 && (id == 7 || !insideStructure(generator, p))) {
                    terrainHits++;
                    if (id == 7 || terrainHits > clearanceLimit) { firstTerrainHit = i; terrainHitId = id; break; }
                }
            }
            if (firstTerrainHit >= 0) break;
        }
        try (DataOutputStream out = new DataOutputStream(new BufferedOutputStream(new FileOutputStream(args[2])))) {
            if (firstTerrainHit >= 0) {
                out.writeInt(clearanceLimit == 0 ? -1 : terrainHitId == 7 ? -4 : -3);
                out.writeInt(firstTerrainHit);
                out.writeByte(terrainHitId);
                if (clearanceLimit > 0) out.writeInt(terrainHits);
                return;
            }
            if (args.length >= 4 && !args[3].equals("-")) {
                List<int[]> targets;
                try (DataInputStream input = new DataInputStream(new FileInputStream(args[3]))) { targets = readPoints(input); }
                for (int[] target : targets) {
                    if (!normalMobList(generator.getPossibleCreatures(net.minecraft.entity.EnumCreatureType.MONSTER, new BlockPos(target[0], target[1], target[2])))) {
                        out.writeInt(-2);
                        out.writeInt(target[0]); out.writeInt(target[1]); out.writeInt(target[2]);
                        return;
                    }
                }
            }
            out.writeInt(points.size());
            out.write(blockIds);
            writeStructures(out, generator);
        }
    }

    private static void inventory(long seed, String input, String output) throws Exception {
        TerrainScan world = new TerrainScan(seed);
        ChunkGeneratorOverworld generator = new ChunkGeneratorOverworld(world, seed, true, "");
        List<int[]> columns;
        try (DataInputStream in = new DataInputStream(new FileInputStream(input))) { columns = readPoints(in); }
        try (DataOutputStream out = new DataOutputStream(new BufferedOutputStream(new FileOutputStream(output)))) {
            out.writeInt(1);
            for (int[] column : columns) {
                Chunk chunk = generator.generateChunk(column[0], column[2]);
                Map<Integer, Integer> counts = new TreeMap<>();
                ByteArrayOutputStream bytes = new ByteArrayOutputStream();
                DataOutputStream records = new DataOutputStream(bytes);
                int count = 0;
                for (int y = 0; y < column[1]; y++) for (int z = 0; z < 16; z++) for (int x = 0; x < 16; x++) {
                    net.minecraft.block.state.IBlockState state = chunk.getBlockState(new BlockPos(x, y, z));
                    net.minecraft.block.Block block = state.getBlock();
                    int id = net.minecraft.block.Block.getIdFromBlock(block);
                    int stateId = (id << 4) | block.getMetaFromState(state);
                    if (id != 0) counts.merge(stateId, 1, Integer::sum);
                    boolean random = block.getTickRandomly();
                    if (random) {
                        records.writeInt(column[0] * 16 + x); records.writeInt(y); records.writeInt(column[2] * 16 + z);
                        records.writeInt(stateId); records.writeBoolean(random); records.writeUTF(state.toString());
                        count++;
                    }
                }
                out.writeInt(column[0]); out.writeInt(column[2]); out.writeInt(column[1]);
                out.writeInt(counts.size());
                for (Map.Entry<Integer,Integer> entry : counts.entrySet()) { out.writeInt(entry.getKey()); out.writeInt(entry.getValue()); }
                out.writeInt(count); out.write(bytes.toByteArray());
            }
        }
    }
}
