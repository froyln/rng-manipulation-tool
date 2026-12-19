import java.io.DataInputStream;
import java.io.FileInputStream;
import java.util.ArrayList;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Random;
import java.util.Set;
import net.minecraft.block.Block;
import net.minecraft.block.properties.IProperty;
import net.minecraft.block.state.IBlockState;
import net.minecraft.util.ResourceLocation;
import net.minecraft.util.math.BlockPos;
import net.minecraft.world.World;
import net.minecraft.world.chunk.storage.ExtendedBlockStorage;

/** Native block-tick phase over captured terrain plus the exported build and cleanup.
 * Uses PortalTickProbe's controlled lighting/chunk fixture; does not run a server tick.
 */
public final class IronCleanupTickProbe {
    private static final class CheckedRandom extends Random {
        Random reference;
        final List<Integer> bounds = new ArrayList<>();
        int calls;
        @Override public int nextInt(int bound) {
            if (calls >= bounds.size() || bound != bounds.get(calls))
                throw new AssertionError("Unexpected World.rand draw #" + calls + " bound=" + bound);
            calls++;
            int value = super.nextInt(bound);
            if (value != reference.nextInt(bound)) throw new AssertionError("RNG state mismatch");
            return value;
        }
        void reset(long seed, int rx, int rz, int chunks) {
            reference = new Random(seed + rx * 341873128712L + rz * 132897987541L + 10387319L);
            bounds.clear(); calls = 0;
            for (int i=0;i<4;i++) bounds.add(60);
            bounds.add(1);
            for (int i=0;i<3;i++) bounds.add(11);
            for (int i=0;i<chunks;i++) bounds.add(16);
        }
    }
    @SuppressWarnings({"rawtypes", "unchecked"})
    private static IBlockState state(String text) {
        int bracket = text.indexOf('[');
        String name = bracket < 0 ? text : text.substring(0, bracket);
        ResourceLocation key = new ResourceLocation(name);
        if (!Block.REGISTRY.containsKey(key)) throw new IllegalArgumentException(text);
        Block block = Block.REGISTRY.getObject(key);
        IBlockState state = block.getDefaultState();
        if (bracket >= 0 && bracket+2 < text.length()) {
            for (String pair : text.substring(bracket+1, text.length()-1).split(",")) {
                String[] entry = pair.split("=");
                IProperty property = block.getBlockState().getProperty(entry[0]);
                if (property == null || !property.parseValue(entry[1]).isPresent())
                    throw new IllegalArgumentException(text);
                state = state.withProperty(property, (Comparable) property.parseValue(entry[1]).get());
            }
        }
        return state;
    }
    public static void main(String[] args) throws Exception {
        // Bootstrap before resolving block names.
        CheckedRandom random = new CheckedRandom();
        PortalTickProbe.ProbeWorld world = PortalTickProbe.fixture(random, 12345, 0, 0, 0, false);
        Set<IBlockState> ticking = new LinkedHashSet<>();
        long seed;
        int rx, rz, chunks;
        int[] expected = new int[3];
        try (DataInputStream input = new DataInputStream(new FileInputStream(args[0]))) {
            if (input.readInt() != 0x49524e01) throw new IllegalArgumentException("Fixture version");
            seed = input.readLong(); rx = input.readInt(); rz = input.readInt();
            world.playerEntities.get(0).setPosition(input.readDouble(), input.readDouble(), input.readDouble());
            for (int i=0;i<3;i++) expected[i] = input.readInt();
            int count = input.readInt();
            if (count < 1 || count > 65535) throw new IllegalArgumentException("Palette cap");
            IBlockState[] palette = new IBlockState[count];
            for (int i=0;i<count;i++) palette[i] = state(input.readUTF());
            chunks = input.readInt();
            if (chunks != 200) throw new IllegalArgumentException("Expected actual Iron footprint of 200 chunks");
            PortalTickProbe.ProbeMap map = (PortalTickProbe.ProbeMap) world.getPlayerChunkMap();
            for (int c=0;c<chunks;c++) {
                int cx = input.readInt(), cz = input.readInt();
                PortalTickProbe.ProbeChunk chunk = new PortalTickProbe.ProbeChunk(world, cx, cz);
                for (int i=0;i<65536;i++) {
                    IBlockState block = palette[input.readUnsignedShort()];
                    if (block.getBlock() == net.minecraft.init.Blocks.AIR) continue;
                    int section = i >> 12;
                    if (chunk.sections[section] == null) chunk.sections[section] = new ExtendedBlockStorage(section*16, true);
                    chunk.sections[section].set(i&15, (i>>8)&15, (i>>4)&15, block);
                    if (block.getBlock().getTickRandomly()) ticking.add(block);
                }
                map.chunks.add(chunk);
            }
            if (input.read() != -1) throw new IllegalArgumentException("Trailing fixture bytes");
        }
        // Exhaust every retained ticking state, rather than relying on sampled positions.
        random.reference = new Random(0);
        for (IBlockState block : ticking)
            block.getBlock().randomTick(world, BlockPos.ORIGIN, block, random);
        for (int trial=0;trial<32;trial++) {
            random.reset(seed, rx, rz, chunks);
            world.setRandomSeed(rx, rz, 10387319);
            for (int i=0;i<4;i++) random.nextInt(60);
            PortalTickProbe.set(world, World.class, "updateLCG", trial * 0x61c88647);
            world.runBlocks();
            if (random.calls != random.bounds.size()) throw new AssertionError("Missing native block-phase draws");
            // Same village boundary and first candidate as the Rust model; no entity is constructed here.
            random.bounds.add(50); random.bounds.add(7000);
            random.bounds.add(16); random.bounds.add(6); random.bounds.add(16);
            random.nextInt(50);
            if (random.nextInt(7000) != 0) throw new AssertionError("Golem gate did not pass");
            int[] offset = {random.nextInt(16)-8, random.nextInt(6)-3, random.nextInt(16)-8};
            for (int i=0;i<3;i++) if (offset[i] != expected[i]) throw new AssertionError("Wrong golem offset");
        }
        // Negative control: retaining a portal is unsafe if its spawning gamerule changes.
        world.getGameRules().setOrCreateGameRule("doMobSpawning", "true");
        random.bounds.clear(); random.calls = 0;
        boolean rejected = false;
        try {
            net.minecraft.init.Blocks.PORTAL.randomTick(world, BlockPos.ORIGIN,
                net.minecraft.init.Blocks.PORTAL.getDefaultState(), random);
        } catch (AssertionError error) {
            if (!error.getMessage().contains("bound=2000")) throw error;
            rejected = true;
        }
        if (!rejected) throw new AssertionError("Portal negative control did not consume RNG");
        System.out.println("PASS: 200 captured cleaned chunks; randomTickSpeed=3; 32 updateLCG starts; "
            + ticking.size() + " retained ticking states; gate=0, offset="
            + expected[0] + "," + expected[1] + "," + expected[2] + "; portal negative rejected");
    }
}
