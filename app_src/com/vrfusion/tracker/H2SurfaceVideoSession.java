package com.vrfusion.tracker;

import android.media.MediaCodec;
import android.media.MediaFormat;
import android.media.MediaCodecInfo;
import android.util.Log;
import android.view.Surface;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.util.function.BooleanSupplier;

/** Real MediaCodec adapter for the exclusive VideoSession.Gate. A future
 * verified coordinator supplies the connected H2 channel and exact Surface
 * owner. No listener, auto-start, legacy route or unverified caller added. */
final class H2SurfaceVideoSession extends VideoSession {
    interface Connection {H2TlsChannel open() throws Exception;default void close(){}}
    private final Surface surface;
    private final H2DecoderAck.Scope scope;
    private final long decoderGeneration;
    private final BooleanSupplier owner;
    private final Connection connection;
    private volatile H2TlsChannel active;
    H2SurfaceVideoSession(Surface surface,H2DecoderAck.Scope scope,long decoderGeneration,BooleanSupplier owner,Connection connection){
        super(scope!=null&&scope.codec==2?HEVC:AVC);
        if(surface==null||scope==null||!scope.valid()||decoderGeneration<=0||owner==null||connection==null)throw new IllegalArgumentException();
        this.surface=surface;this.scope=scope;this.decoderGeneration=decoderGeneration;this.owner=owner;this.connection=connection;
    }
    private boolean current(){return !stopped()&&surface.isValid()&&owner.getAsBoolean();}
    // No second reader/codec. This gate peer only wakes to close the exact
    // authenticated socket when the owner cancels; no codec call here.
    @Override void receive()throws InterruptedException{
        try{synchronized(this){while(!stopped())wait();}}
        finally{H2TlsChannel channel=active;if(channel!=null)try{channel.close();}catch(IOException ignored){}}
    }
    @Override Decoder openDecoder(String mime){throw new IllegalStateException("H2 is not legacy Annex-B");}
    @Override void error(String where,Exception failure){Log.w("H2Surface","H2 session retired: "+where);}
    @Override void decodeOwned()throws Exception{
        try{
        if(!current())return;
        try(H2TlsChannel channel=connection.open()){
            if(channel==null)return;active=channel;
            if(!current())return;
            H2DecodePump.Channel wire=new H2DecodePump.Channel(){
                public boolean current(){return channel.current();}
                public H2Wire.Record readControl()throws IOException{return channel.readControl();}
                public void writeControl(H2Wire.Record record)throws IOException{channel.writeControl(record);}
                public boolean readAu(H2AuFrame.Submit submit)throws IOException{return channel.readAu(submit);}
                public long released(long pts,boolean rendered)throws IOException{return channel.released(pts,rendered);}
            };
            new H2DecodePump(wire,scope,decoderGeneration,this::current,()->System.nanoTime()/1000L).run(this::openPort);
        }
        }finally{active=null;connection.close();}
    }
    private H2DecodePump.Port openPort(H2DecoderAck.Scope selected)throws IOException{
        if(!current())throw new IOException("H2 Surface retired");
        String mime=selected.codec==2?HEVC:AVC;
        MediaFormat format=MediaFormat.createVideoFormat(mime,selected.width,selected.height);
        format.setInteger(MediaFormat.KEY_COLOR_FORMAT,MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface);
        format.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE,H2AuFrame.MAX_PAYLOAD);
        if(selected.codec==2)format.setInteger(MediaFormat.KEY_PROFILE,MediaCodecInfo.CodecProfileLevel.HEVCProfileMain);
        MediaCodec codec=MediaCodec.createDecoderByType(mime);boolean transferred=false;
        try{
            if(!current())throw new IOException("H2 Surface retired");codec.configure(format,surface,null,0);
            if(!current())throw new IOException("H2 Surface retired");codec.start();
            if(!current())throw new IOException("H2 Surface retired");
            H2DecodePump.Port port=new H2DecodePump.Port(){
                final MediaCodec.BufferInfo info=new MediaCodec.BufferInfo();
                public boolean submit(byte[] data,int length,long pts,boolean startup){
                    if(!current())return false;int id=codec.dequeueInputBuffer(20_000L);if(id<0||!current())return false;
                    ByteBuffer input=codec.getInputBuffer(id);if(input==null||length<1||length>input.capacity())return false;
                    input.clear();input.put(data,0,length);if(!current())return false;
                    codec.queueInputBuffer(id,0,length,pts,startup?MediaCodec.BUFFER_FLAG_KEY_FRAME:0);return true;
                }
                public H2DecodePump.Output poll(long timeoutUs){
                    if(!current())return null;
                    // Bound format notifications; no ACK from global output format.
                    for(int i=0;i<4;i++){
                        int id=codec.dequeueOutputBuffer(info,i==0?timeoutUs:0);
                        if(id==MediaCodec.INFO_TRY_AGAIN_LATER)return null;
                        if(id<0)continue;
                        boolean picture=(info.flags&MediaCodec.BUFFER_FLAG_CODEC_CONFIG)==0;
                        boolean eos=(info.flags&MediaCodec.BUFFER_FLAG_END_OF_STREAM)!=0;
                        H2DecoderAck.Output geometry=picture&&!eos?geometry(codec,id):null;
                        return new H2DecodePump.Output(id,info.presentationTimeUs,picture,eos,geometry);
                    }
                    throw new IllegalStateException("H2 output format churn");
                }
                public void release(int id,boolean render){
                    if(render&&!current()){codec.releaseOutputBuffer(id,false);throw new IllegalStateException("H2 Surface retired");}
                    codec.releaseOutputBuffer(id,render);
                }
                public void close(){releaseCodec(codec);}
            };transferred=true;return port;
        }finally{if(!transferred)releaseCodec(codec);}
    }
    private void releaseCodec(MediaCodec codec){boolean ok=false;try{codec.release();ok=true;}finally{if(!ok)releaseUncertain();}}
    private static H2DecoderAck.Output geometry(MediaCodec codec,int id){
        try{
            MediaFormat f=codec.getOutputFormat(id);
            if(f.containsKey(MediaFormat.KEY_COLOR_TRANSFER)&&f.getInteger(MediaFormat.KEY_COLOR_TRANSFER)!=MediaFormat.COLOR_TRANSFER_SDR_VIDEO)return null;
            String[] keys={"crop-left","crop-top","crop-right","crop-bottom"};int mask=0;int[] values=new int[4];
            for(int i=0;i<4;i++)if(f.containsKey(keys[i])){mask|=1<<i;values[i]=f.getInteger(keys[i]);}
            return new H2DecoderAck.Output(f.getInteger(MediaFormat.KEY_WIDTH),f.getInteger(MediaFormat.KEY_HEIGHT),mask,values[0],values[1],values[2],values[3]);
        }catch(RuntimeException unavailable){return null;}
    }
}
