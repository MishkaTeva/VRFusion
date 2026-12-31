package com.vrfusion.tracker;
import java.nio.file.*;
import java.util.List;
public final class PowerReportReceiptTest {
    private static void check(boolean ok){if(!ok)throw new AssertionError("power report receipt");}
    public static void main(String[] args)throws Exception{
        List<String> fixtures=Files.readAllLines(Paths.get("tests/fixtures/android_local_report_v1.jsonl"),java.nio.charset.StandardCharsets.UTF_8);
        PowerDiagnostics.Sample sample=new PowerDiagnostics.Sample(420,4120,-812345,PowerDiagnostics.Plug.USB,PowerDiagnostics.Charge.CHARGING,PowerDiagnostics.Thermal.MODERATE,0.3f,100L,true);
        String expected=fixtures.get(4);check(expected.equals(LocalDiagnosticExport.power(sample)));
        check(!expected.contains("812345")&&!expected.contains("sampledAt")&&!expected.contains("headroom"));
        PowerReportReceipt r=PowerReportReceipt.create(sample,110,true);check(expected.equals(r.current(110,true)));check(expected.equals(r.current(5099,true)));check(r.current(5100,true)==null&&r.current(5101,true)==null);
        r=PowerReportReceipt.create(sample,110,true);check(r.current(109,true)==null&&r.current(110,true)==null);
        r=PowerReportReceipt.create(sample,110,true);check(r.current(110,false)==null&&r.current(111,true)==null);
        r=PowerReportReceipt.create(sample,110,true);r.clear();check(r.current(111,true)==null);
        check(PowerReportReceipt.create(sample,99,true)==null&&PowerReportReceipt.create(sample,5100,true)==null&&PowerReportReceipt.create(sample,110,false)==null);
        PowerDiagnostics.Sample light=new PowerDiagnostics.Sample(0,0,0,null,null,PowerDiagnostics.Thermal.LIGHT,null,100L,false);
        check(fixtures.get(5).equals(LocalDiagnosticExport.power(light)));
        check(PowerReportReceipt.create(new PowerDiagnostics.Sample(0,0,0,null,null,null),110,true)==null);
        System.out.println("POWER_REPORT_RECEIPT_PASS");
    }
}
