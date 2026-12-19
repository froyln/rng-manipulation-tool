import java.io.*;
import net.minecraft.block.Block;
import net.minecraft.block.state.IBlockState;
import net.minecraft.init.Bootstrap;
import net.minecraft.nbt.*;

/** Use the pinned game to translate legacy IDs/metadata, preserving redstone states. */
public class LegacyPalette {
 public static void main(String[] args) throws Exception {
  PrintStream err=System.err;
  try {
   Bootstrap.register();
   if (args.length == 3 && args[0].equals("--reverse")) {
    NBTTagCompound root;
    try(InputStream in=new FileInputStream(args[1])) {root=CompressedStreamTools.readCompressed(in);}
    NBTTagList palette=root.getTagList("Palette",10);
    for(int i=0;i<palette.tagCount();i++) {
     NBTTagCompound entry=palette.getCompoundTagAt(i);
     NBTTagCompound stateTag=entry.getCompoundTag("State");
     Block block=Block.getBlockFromName(stateTag.getString("Name"));
     if(block==null) throw new IllegalArgumentException("Unknown block "+stateTag.getString("Name"));
     IBlockState state=NBTUtil.readBlockState(stateTag);
     entry.setInteger("Legacy",Block.getIdFromBlock(block)*16+block.getMetaFromState(state));
    }
    try(OutputStream out=new FileOutputStream(args[2])) {CompressedStreamTools.writeCompressed(root,out);}
    return;
   }
   NBTTagList states=new NBTTagList();
   try(DataInputStream in=new DataInputStream(new FileInputStream(args[0]))) {
    while(in.available()>0) {
     int legacy=in.readUnsignedShort();
     Block block=Block.getBlockById(legacy>>4);
     if(block==null || Block.getIdFromBlock(block)!=(legacy>>4)) throw new IllegalArgumentException("Unknown block ID "+(legacy>>4));
     NBTTagCompound entry=new NBTTagCompound();entry.setInteger("Legacy",legacy);
     entry.setBoolean("TickRandomly",block.getTickRandomly());
     entry.setTag("State",NBTUtil.writeBlockState(new NBTTagCompound(),block.getStateFromMeta(legacy&15)));
     states.appendTag(entry);
    }
   }
   NBTTagCompound root=new NBTTagCompound();root.setTag("States",states);
   try(OutputStream out=new FileOutputStream(args[1])) {CompressedStreamTools.writeCompressed(root,out);}
  } catch(Throwable error) {error.printStackTrace(err);System.exit(1);}
 }
}
