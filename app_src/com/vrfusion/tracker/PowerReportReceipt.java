package com.vrfusion.tracker;

/** A short-lived manual export of the existing local power snapshot. No new read,
 * raw current, charger power, device identity, or clock value leaves the phone. */
final class PowerReportReceipt {
    static final long MAX_AGE_MS=5000L;
    private final long sampled;
    private long high;
    private String value;
    private PowerReportReceipt(String value,long sampled,long now){this.value=value;this.sampled=sampled;this.high=now;}
    static PowerReportReceipt create(PowerDiagnostics.Sample sample,long now,boolean eligible){
        if(!eligible||sample==null||sample.sampledAtMs<0||now<sample.sampledAtMs||now-sample.sampledAtMs>=MAX_AGE_MS)return null;
        String value=LocalDiagnosticExport.power(sample);
        return value==null?null:new PowerReportReceipt(value,sample.sampledAtMs,now);
    }
    String current(long now,boolean eligible){
        if(!eligible||value==null||now<high||now<sampled||now-sampled>=MAX_AGE_MS){value=null;return null;}
        high=now;return value;
    }
    void clear(){value=null;}
}
