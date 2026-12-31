package com.vrfusion.tracker;

import java.io.IOException;
import java.util.HashSet;
import java.util.Set;
import java.util.function.BooleanSupplier;
import java.util.function.LongSupplier;

/** Complete-AU decoder-owner loop. The channel is already authenticated and
 * the caller owns the exclusive Surface/codec reservation. No legacy sniff. */
final class H2DecodePump {
    interface Channel {
        boolean current();
        H2Wire.Record readControl() throws IOException;
        void writeControl(H2Wire.Record record) throws IOException;
        boolean readAu(H2AuFrame.Submit submit) throws IOException;
        long released(long pts,boolean rendered) throws IOException;
    }
    interface Port extends AutoCloseable {
        boolean submit(byte[] data,int length,long pts,boolean startup);
        Output poll(long timeoutUs);
        void release(int id,boolean render);
        @Override void close();
    }
    interface Factory {Port open(H2DecoderAck.Scope scope) throws Exception;}
    static final class Output {
        final int id; final long pts; final boolean picture,eos;
        final H2DecoderAck.Output geometry;
        Output(int id,long pts,boolean picture,boolean eos,H2DecoderAck.Output geometry){
            this.id=id;this.pts=pts;this.picture=picture;this.eos=eos;this.geometry=geometry;
        }
    }
    private final Channel channel;
    private final H2DecoderAck.Scope scope;
    private final long decoder;
    private final BooleanSupplier owner;
    private final LongSupplier micros;
    private final Set<Long> queued=new HashSet<>();
    private long lastPts,lastRendered,lastVisible,submitted;
    H2DecodePump(Channel channel,H2DecoderAck.Scope scope,long decoder,BooleanSupplier owner,LongSupplier micros){
        if(channel==null||scope==null||!scope.valid()||decoder<=0||owner==null||micros==null)throw new IllegalArgumentException();
        this.channel=channel;this.scope=scope;this.decoder=decoder;this.owner=owner;this.micros=micros;
    }
    private boolean current(){return owner.getAsBoolean()&&channel.current();}
    private void require()throws IOException{if(!current())throw new IOException("H2 decoder owner retired");}
    private H2Wire.Record record(H2Wire.Kind kind,long ordinal,H2DecoderAck.Output output){return new H2Wire.Record(kind,scope,decoder,ordinal,output);}
    void run(Factory factory)throws Exception{
        require();H2Wire.Record offer=channel.readControl();
        if(offer==null||offer.kind!=H2Wire.Kind.OFFER||offer.scope==null||!scope.matches(offer.scope))throw new IOException("H2 offer mismatch");
        require();try(Port port=factory.open(scope)){
            if(port==null)throw new IOException("H2 decoder unavailable");
            require();channel.writeControl(record(H2Wire.Kind.CONFIGURED,0,null));
            while(current()){
                drain(port,0);
                if(!channel.readAu((ordinal,data,length,startup)->{
                    if(!current()||queued.size()>=32||ordinal!=submitted+1||lastPts==Long.MAX_VALUE)return 0;
                    long pts=Math.max(lastPts+1,Math.max(1,micros.getAsLong()));
                    if(!port.submit(data,length,pts,startup)||!current())return 0;
                    queued.add(pts);lastPts=pts;submitted=ordinal;return pts;
                }))throw new IOException("H2 AU refused");
                require();
                // At the last permitted startup AU, wait for real output once;
                // do not read a ninth frame while the PC waits for VISIBLE.
                drain(port,lastVisible==0&&submitted==8?200_000L:2_000L);
                if(lastVisible==0&&submitted==8)throw new IOException("H2 startup output unavailable");
            }
        }finally{queued.clear();}
    }
    private void drain(Port port,long waitUs)throws IOException{
        long start=System.nanoTime();
        for(int i=0;i<34;i++){
            // A config/format notification does not consume the startup
            // picture wait; all polls share one absolute budget.
            long elapsed=Math.max(0,(System.nanoTime()-start)/1000L);
            long remaining=(i==0||lastVisible==0&&submitted==8)?Math.max(0,waitUs-elapsed):0;
            require();Output out=port.poll(remaining);
            if(out==null)return;
            if(!out.picture||out.eos){port.release(out.id,false);if(out.eos)throw new IOException("H2 EOS");continue;}
            // A stale/unknown output must NEVER reach the Surface. The TLS
            // ledger independently consumes its PTS only after release.
            boolean known=queued.remove(out.pts);
            boolean geometry=out.geometry!=null&&out.geometry.width>0&&out.geometry.height>0&&out.geometry.width<=4096&&out.geometry.height<=4096&&out.geometry.matches(scope);
            boolean render=known&&geometry&&out.pts>lastRendered&&current();
            port.release(out.id,render);
            if(!known||!geometry)throw new IOException("H2 output identity or geometry mismatch");
            require();long ordinal=channel.released(out.pts,render);
            if(render){
                if(ordinal<=lastVisible||ordinal>submitted)throw new IOException("H2 visible ordinal mismatch");
                lastRendered=out.pts;lastVisible=ordinal;
                require();channel.writeControl(record(H2Wire.Kind.VISIBLE,ordinal,out.geometry));
            }else if(ordinal!=0)throw new IOException("H2 dropped output acquired ordinal");
        }
        throw new IOException("H2 output drain overflow");
    }
}
