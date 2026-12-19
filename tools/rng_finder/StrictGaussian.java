/** Pinned Java8 StrictMath backend; does not own or advance any RNG. */
public strictfp class StrictGaussian {
    public static void main(String[] args) {
        double s=Double.longBitsToDouble(Long.parseUnsignedLong(args[0],16));
        if (!(s>0 && s<1)) throw new IllegalArgumentException("accepted polar radius required");
        System.out.printf("%016x%n",Double.doubleToRawLongBits(StrictMath.sqrt(-2 * StrictMath.log(s)/s)));
    }
}
