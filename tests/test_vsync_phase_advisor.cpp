#include "../driver_vrfusion/src/vsync_phase_advisor.h"
#include <cstdlib>
#include <iostream>

using namespace vrfusion::vsync_phase;
#define CHECK(x) do { if(!(x)){std::cerr<<"failed: "<<#x<<" at "<<__LINE__<<'\n';std::exit(1);} } while(false)

static constexpr Scope same{17,0x100000001ULL,23,23};
static constexpr Scope cross{17,0x100000001ULL,23,41};
static constexpr int64_t base=9000000000000000000LL;
static int64_t Round(double x){return static_cast<int64_t>(std::llround(x));}
static int64_t At(int64_t start,double period,std::size_t i){
    return start+Round(period*static_cast<double>(i));
}
static std::optional<Report> Query(Advisor& a,Scope scope,int64_t now,int64_t tick){
    return a.Estimate({now},{scope,{tick}});
}
static bool Feed(Advisor& a,Scope scope,uint64_t seq,int64_t source,int64_t pc){
    return a.Observe({scope,seq,{source},{pc}});
}

static void RatesAndWrap(){
    // Independent analytic grid at arbitrary large monotonic clock origin:
    // integer rounding alone causes <=1ns endpoint error.
    constexpr double rates[]={1.0,24.0,48.0,59.94,72.0,75.5,89.9,90.0,100.0,120.0,144.0,999.5,1000.0};
    unsigned oracle=0;
    for(double hz:rates){
        const double p=1.0e9/hz;
        for(double drift:{-2500.0,0.0,2500.0}){
            const double actual=p*(1.0+drift/1.0e6);
            Advisor a(true,same,hz);
            for(std::size_t i=0;i<Advisor::kWindow;++i){
                const int64_t at=At(base,actual,i);
                CHECK(Feed(a,same,100+i,at,at+100));
                if(i+1<Advisor::kWindow)CHECK(!Query(a,same,at+100,at));
            }
            const int64_t last=At(base,actual,7);
            int64_t now=last+Round(p);
            // Independent oracle uses known actual callback positions, not
            // remainder from estimator. Test offsets from previous/next ticks.
            for(int cycle:{-1,0,1}){
                for(int hundredths:{-37,-25,-10,0,10,25,37}){
                    const double relative=actual*(static_cast<double>(cycle)+
                        static_cast<double>(hundredths)/100.0);
                    const int64_t tick=last+Round(relative);
                    if(tick>now)now=tick;
                    const auto e=Query(a,same,now,tick);
                    CHECK(e);
                    CHECK(std::abs(e->periodNs-actual)<1.0);
                    CHECK(std::abs(e->estimatedHz-1.0e9/actual)<0.002);
                    const double knownPhase=-actual*static_cast<double>(hundredths)/100.0;
                    CHECK(std::abs(e->phaseNs-knownPhase)<3.0);
                    CHECK(std::abs(e->modelDriftPpm-drift)<0.3);
                    CHECK(e->uncertaintyNs>=std::abs(e->phaseNs-knownPhase));
                    ++oracle;
                }
            }
            const int64_t half=last+Round(actual/2.0);
            CHECK(!Query(a,same,now,half)); // half wrap ambiguous
        }
    }
    std::cout<<"analytic phase cases "<<oracle<<'\n';
}
static void ReceiptAndUncertainty(){
    constexpr double p=1.0e9/120.0;
    const int64_t source=1000000000000LL,pc=base;
    ClockReceipt r{cross,{source},{pc},{pc},{pc+2000000000LL},30000.0,40.0};
    Advisor a(true,cross,120,r);
    for(std::size_t i=0;i<8;++i)CHECK(Feed(a,cross,1+i,At(source,p,i),At(pc,p,i)+50000));
    const int64_t last=At(pc,p,7),now=last+100000;
    const auto e=Query(a,cross,now,last-1500000);
    CHECK(e && std::abs(e->phaseNs-1500000.0)<1.0);
    CHECK(e->uncertaintyNs>=30000.0);
    // Actual clock may differ from translated anchor by the stated bound.
    for(int64_t bias:{-30000LL,30000LL})
        CHECK(std::abs(e->phaseNs-(1500000.0+static_cast<double>(bias)))<=e->uncertaintyNs);
    CHECK(!Query(a,cross,now,last-Round(p/2.0)+10000));
    CHECK(!Query(a,cross,last+Round(2*p)+1,last)); // stale callback
    CHECK(!Query(a,cross,r.expires.value,last)); // expired receipt
    ClockReceipt shortR=r;shortR.expires.value=last+50001;
    Advisor expiry(true,cross,120,shortR);
    for(std::size_t i=0;i<8;++i)CHECK(Feed(expiry,cross,1+i,At(source,p,i),At(pc,p,i)+50000));
    CHECK(Query(expiry,cross,shortR.expires.value-1,last));
    CHECK(!Query(expiry,cross,shortR.expires.value,last));
    ClockReceipt uncertain=r;uncertain.uncertaintyNs=300000.0;
    Advisor b(true,cross,120,uncertain);
    CHECK(!Feed(b,cross,1,source,pc+50000));
    ClockReceipt wrong=r;wrong.scope.generation=1; // same low32, distinct high32
    Advisor wrongScope(true,cross,120,wrong);
    CHECK(!Feed(wrongScope,cross,1,source,pc+50000));
    Advisor noReceipt(true,cross,120);
    CHECK(!Feed(noReceipt,cross,1,source,pc+50000));
    Advisor conflicting(true,same,120,r);
    CHECK(!Feed(conflicting,same,1,pc,pc+50000));
}
static void FaultsAndOff(){
    constexpr double p=1.0e9/90.0;
    const auto fill=[&](Advisor& a,std::size_t n){
        for(std::size_t i=0;i<n;++i)CHECK(Feed(a,same,1+i,At(base,p,i),At(base,p,i)+10));
    };
    for(int fault=0;fault<9;++fault){
        Advisor a(true,same,90);
        fill(a,8);
        const int64_t last=At(base,p,7);
        CHECK(Query(a,same,last+10,last));
        const int64_t next=At(base,p,8);
        Scope scope=same; uint64_t seq=9;int64_t timestamp=next,received=next+10;
        switch(fault){
        case 0: seq=8;break; // duplicate
        case 1: seq=10;break; // skip
        case 2: seq=7;break; // reorder
        case 3: timestamp=last-1;break;
        case 4: received=last;break; // PC rollback
        case 5: scope.session++;break;
        case 6: scope.generation=1;break;
        case 7: timestamp=next+2000000;received=timestamp+10;break; // phase step
        case 8: received=next+Round(3*p);break; // stale/batched
        }
        CHECK(!Feed(a,scope,seq,timestamp,received));
        CHECK(!Feed(a,same,9,next,next+10)); // never resume failed scope
        CHECK(!Query(a,same,next+10,next));
    }
    // Individual intervals are plausible, but accumulated trend is not;
    // alternating waveform fits endpoint period poorly => reject full window.
    Advisor jitter(true,same,90);
    for(std::size_t i=0;i<7;++i){
        const int64_t at=At(base,p,i)+(i%2?400000:0);
        CHECK(Feed(jitter,same,1+i,at,at+10));
    }
    const int64_t last=At(base,p,7)+400000;
    CHECK(!Feed(jitter,same,8,last,last+10));
    Advisor rateStep(true,same,90);
    for(std::size_t i=0;i<7;++i){
        const int64_t at=At(base,p*1.01,i);
        CHECK(Feed(rateStep,same,1+i,at,at+10));
    }
    CHECK(!Feed(rateStep,same,8,At(base,p*1.01,7),At(base,p*1.01,7)+10));
    Advisor rollback(true,same,90);fill(rollback,8);
    CHECK(!Query(rollback,same,At(base,p,7),At(base,p,7)));
    CHECK(!Query(rollback,same,At(base,p,7)+100,At(base,p,7)));
    Advisor off(false,same,90);
    CHECK(!Feed(off,same,1,base,base+10));
    CHECK(!Query(off,same,base+10,base));
    // Fresh generation explicitly creates clean estimator, old input cannot
    // use its sequence even when only high 32 bits of generation differ.
    Scope fresh=same;fresh.generation++;
    Advisor freshA(true,fresh,90);
    for(std::size_t i=0;i<8;++i)CHECK(Feed(freshA,fresh,1+i,At(base,p,i),At(base,p,i)+10));
    CHECK(Query(freshA,fresh,At(base,p,7)+10,At(base,p,7)));
    CHECK(!Query(freshA,same,At(base,p,7)+10,At(base,p,7)));
    CHECK(!Feed(freshA,same,9,At(base,p,8),At(base,p,8)+10));
}
static void RollingAndClockAging(){
    // Smooth timebase drift with bounded per-callback noise across 1000 windows.
    constexpr double nominal=1.0e9/59.94;
    constexpr double actual=nominal*1.0003;
    Advisor a(true,same,59.94);
    for(std::size_t i=0;i<1007;++i){
        const int64_t clean=At(base,actual,i);
        const int64_t noisy=clean+(i%2?10000:-10000);
        CHECK(Feed(a,same,1+i,noisy,noisy+50000));
        if(i>=7){
            // Fixed independent physical-free software oracle; last callback
            // jitter is known and the estimator uses noisy sample timestamps.
            const int64_t tick=clean-1000000;
            const auto e=Query(a,same,noisy+50000,tick);
            CHECK(e && std::abs(e->phaseNs-1000000.0)<=e->uncertaintyNs);
            CHECK(std::abs(e->periodNs-actual)<3000.0);
        }
    }
    // Receipt uncertainty grows past permitted jitter before TTL expiration.
    // At 1Hz long windows are possible with a sufficiently fresh receipt.
    const int64_t s0=1000000000LL,p0=1000000000000LL;
    ClockReceipt r{cross,{s0},{p0},{p0},{p0+30000000000LL},10000.0,30.0};
    Advisor b(true,cross,1,r);
    for(std::size_t i=0;i<8;++i)
        CHECK(Feed(b,cross,1+i,s0+static_cast<int64_t>(i)*1000000000LL,
                    p0+static_cast<int64_t>(i)*1000000000LL+10000));
    CHECK(Query(b,cross,p0+7000010000LL,p0+7000000000LL));
    CHECK(!Query(b,cross,p0+8100000000LL,p0+7000000000LL));
}
static void WanderEnvelope(){
    // Entire allowed range can be traversed between observed fit and the
    // next event. Using only nominal± tolerance misses the opposite edge.
    constexpr int64_t nominal=10000000;
    for(int sign:{-1,1}){
        const int64_t past=nominal+sign*49000;
        const int64_t future=nominal-sign*49000;
        Advisor a(true,same,100);
        for(std::size_t i=0;i<8;++i){
            const int64_t at=base+past*static_cast<int64_t>(i);
            CHECK(Feed(a,same,1+i,at,at+10));
        }
        const int64_t last=base+7*past;
        for(int intervals:{1,2}){
            const int64_t tick=last+intervals*past;
            const auto e=Query(a,same,tick,tick);
            CHECK(e);
            CHECK(std::abs(e->phaseNs)<1.0);
            const double trueModelPhase=static_cast<double>(intervals*(future-past));
            CHECK(e->uncertaintyNs>=std::abs(trueModelPhase-e->phaseNs));
        }
    }
}
static void Bounds(){
    for(double hz:{0.0,-1.0,0.999,1000.01,
                   std::numeric_limits<double>::quiet_NaN(),
                   std::numeric_limits<double>::infinity()}){
        Advisor a(true,same,hz);CHECK(!Feed(a,same,1,base,base+10));
    }
    Advisor invalid(true,Scope{},60);CHECK(!Feed(invalid,{},1,base,base+10));
    Advisor wrapSeq(true,same,60);
    CHECK(Feed(wrapSeq,same,UINT64_MAX,base,base+10));
    CHECK(!Feed(wrapSeq,same,0,base+16666667,base+16666677));
    ClockReceipt overflow{cross,{0},{INT64_MAX-100},{INT64_MAX-100},
        {INT64_MAX},0,0};
    Advisor a(true,cross,60,overflow);
    CHECK(!Feed(a,cross,1,101,INT64_MAX-1));
    Advisor negative(true,same,60);
    CHECK(!Feed(negative,same,1,-1,100));
    Advisor future(true,same,60);
    CHECK(!Feed(future,same,1,100,99));
}
int main(){
    RatesAndWrap();ReceiptAndUncertainty();FaultsAndOff();RollingAndClockAging();WanderEnvelope();Bounds();
    std::cout<<"C1 VSync phase advisor PASS\n";
}
