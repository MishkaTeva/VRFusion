import android.media.*;
import android.graphics.ImageFormat;
import android.os.*;
import java.io.*;
import java.nio.*;
import java.nio.file.*;
import java.util.*;

public final class H2DecoderProbe {
 static final int W=1440,H=720,N=120,MAX=16*1024*1024;
 static ArrayList<byte[]> split(byte[] b, boolean hevc) throws Exception {
   ArrayList<Integer> starts=new ArrayList<>();
   for(int i=0;i+4<b.length;i++){
     if(b[i]!=0||b[i+1]!=0) continue;
     int k=b[i+2]==1?3:(b[i+2]==0&&b[i+3]==1?4:0);
     if(k==0||i+k>=b.length) continue;
     int t=hevc?(b[i+k]>>1)&63:b[i+k]&31;
     if(t==(hevc?35:9)) starts.add(i);
     i+=k-1;
   }
   if(starts.size()!=N||starts.get(0)!=0) throw new IOException("AUD count/prefix "+starts.size());
   ArrayList<byte[]> aus=new ArrayList<>();
   for(int j=0;j<N;j++){
     int a=starts.get(j),z=j+1<N?starts.get(j+1):b.length;
     if(z<=a||z-a>1024*1024) throw new IOException("AU size");
     aus.add(Arrays.copyOfRange(b,a,z));
   }
   return aus;
 }
 static void run(String mime,String path,boolean surface,int rate) throws Exception {
   File f=new File(path); if(f.length()<=0||f.length()>MAX) throw new IOException("extent");
   ArrayList<byte[]> aus=split(Files.readAllBytes(f.toPath()),mime.equals("video/hevc"));
   MediaCodecInfo selected=null;
   for(MediaCodecInfo i:new MediaCodecList(MediaCodecList.REGULAR_CODECS).getCodecInfos()){
     if(i.isEncoder()||!i.isHardwareAccelerated()||i.isSoftwareOnly()) continue;
     for(String type:i.getSupportedTypes()) if(type.equalsIgnoreCase(mime)){
       MediaCodecInfo.CodecCapabilities c=i.getCapabilitiesForType(type);
       int wanted=surface?MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface:MediaCodecInfo.CodecCapabilities.COLOR_FormatYUV420Flexible;
       boolean color=false;for(int v:c.colorFormats)if(v==wanted)color=true;
       if(color&&c.getVideoCapabilities().areSizeAndRateSupported(W,H,rate)){selected=i;break;}
     }
     if(selected!=null) break;
   }
   if(selected==null) throw new IOException("hardware candidate unavailable for rate="+rate);
   MediaCodec codec=null;ImageReader reader=null;
   int input=0,output=0,images=0;boolean eosIn=false,eosOut=false,fmt=false;
   HashSet<Long> pts=new HashSet<>();
   try{
     if(surface) reader=ImageReader.newInstance(W,H,ImageFormat.YUV_420_888,4);
     codec=MediaCodec.createByCodecName(selected.getName());
     MediaFormat format=MediaFormat.createVideoFormat(mime,W,H);
     format.setInteger(MediaFormat.KEY_FRAME_RATE,rate);
     if(!surface)format.setInteger(MediaFormat.KEY_COLOR_FORMAT,MediaCodecInfo.CodecCapabilities.COLOR_FormatYUV420Flexible);
     codec.configure(format,surface?reader.getSurface():null,null,0);
     codec.start();
     MediaCodec.BufferInfo info=new MediaCodec.BufferInfo();
     long start=SystemClock.elapsedRealtime();
     long deadline=start+20000L;
     while(!eosOut&&SystemClock.elapsedRealtime()<deadline){
       if(!eosIn){
         int idx=codec.dequeueInputBuffer(1000);
         if(idx>=0){
           ByteBuffer buf=codec.getInputBuffer(idx);
           if(buf==null)throw new IOException("null input");
           buf.clear();
           if(input<N){
             byte[] au=aus.get(input);
             if(buf.remaining()<au.length)throw new IOException("input capacity");
             buf.put(au);codec.queueInputBuffer(idx,0,au.length,input*1000000L/rate,0);input++;
           }else{codec.queueInputBuffer(idx,0,0,N*1000000L/rate,MediaCodec.BUFFER_FLAG_END_OF_STREAM);eosIn=true;}
         }
       }
       int idx=codec.dequeueOutputBuffer(info,1000);
       if(idx==MediaCodec.INFO_OUTPUT_FORMAT_CHANGED){
         MediaFormat out=codec.getOutputFormat();
         int w=out.getInteger(MediaFormat.KEY_WIDTH),h=out.getInteger(MediaFormat.KEY_HEIGHT);
         if(out.containsKey("crop-right"))w=out.getInteger("crop-right")-out.getInteger("crop-left")+1;
         if(out.containsKey("crop-bottom"))h=out.getInteger("crop-bottom")-out.getInteger("crop-top")+1;
         if(w!=W||h!=H)throw new IOException("decoded size "+w+"x"+h);
         fmt=true;
       }else if(idx>=0){
         boolean frame=info.size>0&&(info.flags&MediaCodec.BUFFER_FLAG_CODEC_CONFIG)==0;
         if(frame){
           if(!pts.add(info.presentationTimeUs))throw new IOException("duplicate PTS");
           output++;
           if(!surface){
             Image image=codec.getOutputImage(idx);
             if(image==null)throw new IOException("no image");
             try{if(image.getCropRect().width()!=W||image.getCropRect().height()!=H)throw new IOException("image size");images++;}finally{image.close();}
           }
         }
         eosOut=(info.flags&MediaCodec.BUFFER_FLAG_END_OF_STREAM)!=0;
         codec.releaseOutputBuffer(idx,surface&&frame);
       }
       if(surface){ Image image;while((image=reader.acquireNextImage())!=null){try{if(image.getCropRect().width()!=W||image.getCropRect().height()!=H)throw new IOException("surface dimensions");images++;}finally{image.close();}} }
     }
     if(surface){long drain=SystemClock.elapsedRealtime()+1500;while(images<output&&SystemClock.elapsedRealtime()<drain){Image image=reader.acquireNextImage();if(image==null){Thread.sleep(5);continue;}try{if(image.getCropRect().width()!=W||image.getCropRect().height()!=H)throw new IOException("surface size");images++;}finally{image.close();}}}
     for(int j=0;j<N;j++)if(!pts.contains(j*1000000L/rate))throw new IOException("missing PTS "+j);
     if(!fmt||!eosOut||input!=N||output!=N||images!=N)throw new IOException("unverified result in="+input+" out="+output+" images="+images+" eos="+eosOut);
     System.out.println("PASS "+mime+" hardware=true "+(surface?"surface":"image")+" "+W+"x"+H+" frames="+output+" images="+images+" eos=true unique_pts="+pts.size()+" target_rate="+rate+" elapsed_ms="+(SystemClock.elapsedRealtime()-start));
   }finally{if(codec!=null){try{codec.stop();}finally{codec.release();}}if(reader!=null)reader.close();}
 }
 public static void main(String[] args) throws Exception{
   if((args.length!=3&&args.length!=4)||(!args[0].equals("video/avc")&&!args[0].equals("video/hevc"))||(!args[2].equals("surface")&&!args[2].equals("image")))throw new IllegalArgumentException("args");
   int rate=args.length==4?Integer.parseInt(args[3]):60;
   if(rate!=60&&rate!=90&&rate!=120)throw new IllegalArgumentException("rate");
   Looper.prepareMainLooper();run(args[0],args[1],args[2].equals("surface"),rate);
 }
}
