import java.util.Random;
import java.lang.reflect.Field;
import java.util.concurrent.atomic.AtomicLong;

/** Independent JDK vectors, not Minecraft observations. */
public class QuadResetReference {
    static class Counted extends Random {
        long draws;
        Counted(long seed) { super(seed); }
        protected int next(int bits) { draws++; return super.next(bits); }
    }
    static long state(Random random) throws Exception {
        Field field=Random.class.getDeclaredField("seed"); field.setAccessible(true);
        return ((AtomicLong)field.get(random)).get();
    }
    public static void main(String[] args) throws Exception {
        long seed=Long.parseLong(args[0]); int x=Integer.parseInt(args[1]),z=Integer.parseInt(args[2]);
        long mixed=seed+x*341873128712L+z*132897987541L+10387319;
        Counted random=new Counted(mixed);
        long entry=state(random);
        for(int i=0;i<4;i++) random.nextInt(60);
        long reset=state(random),draws=random.draws;
        for(int a=0;a<=2;a++) {
            System.out.println(entry+","+reset+","+draws+","+a+","+state(random));
            random.nextInt();
        }
    }
}
