#include "../driver_vrfusion/src/primary_transfer.h"
#include "../driver_vrfusion/src/primary_handoff.h"
#include "../driver_vrfusion/src/imu_session_control.h"
#include <cstdlib>
#include <iostream>

using namespace vrfusion;
#define CHECK(x) do { if(!(x)) {std::cerr<<"failed: "<<#x<<" at "<<__LINE__<<'\n';std::exit(1);} } while(false)

static const std::string aNonce(32,'a'),aEpoch(32,'b'),bNonce(32,'c'),bEpoch(32,'d'),cNonce(32,'e'),cEpoch(32,'f');
static const std::string aIp="192.168.1.2",bIp="192.168.1.3",cIp="192.168.1.4";
struct Fixture {
    ImuSession s;
    PrimaryHandoff h{s};
    unsigned resets=0;
    auto Reset() {return [this](uint64_t) noexcept {++resets;return true;};}
    Fixture(){bool changed=false;CHECK(s.Bind(aIp,aNonce,100,changed,aEpoch)&&changed);}
    PrimaryHandoff::Candidate Candidate(){return {PrimaryHandoff::Role::Primary,bIp,bNonce,bEpoch,100,1000};}
    uint64_t Begin(){auto g=h.Prepare(Candidate(),110,true);CHECK(g);return *g;}
    void Revoke(uint64_t g){CHECK(h.RevokeOld(g,aNonce,120,Reset()));CHECK(!s.Bound());}
    PrimaryHandoff::DecoderProof Proof(uint64_t g){return {g,bIp,bEpoch,121,800,true};}
    bool Allows(const std::string& ip,uint64_t now){uint32_t val=0;CHECK(ParseImuSessionIp(ip,val));return s.Allows(val,now);}
};

// Even an rvalue callback is invoked as a named lvalue by this API.
struct SafeLvalueReset {
    unsigned* resets;
    bool operator()(uint64_t) & noexcept {++*resets;return true;}
    bool operator()(uint64_t) && =delete;
};

using Transfer = PrimaryTransfer;
struct TransferFixture final : Transfer::Authority {
    ImuSession s;
    Transfer transfer{s, *this};
    Transfer::Selection selection{1, {1, 21, 31, aIp}, {2, 22, 32, bIp}, Transfer::Role::Primary, aEpoch, 1};
    Transfer::Grant grant{selection, bNonce, bEpoch, 100, 1000};
    Transfer::Ack ack{1, 1, 41, selection.target, bEpoch, 121, 500, true};
    bool authenticated = true, silent = true, stopped = true, published = true;
    unsigned resets = 0;
    TransferFixture() {
        bool changed = false;
        CHECK(s.Bind(aIp, aNonce, 100, changed, aEpoch) && changed);
    }
    const Transfer::Grant* Current() const noexcept override { return authenticated ? &grant : nullptr; }
    const Transfer::Ack* Decoder() const noexcept override { return published ? &ack : nullptr; }
    bool AudioOff() const noexcept override { return silent; }
    bool OldStopped(uint64_t request, uint64_t generation) const noexcept override {
        return stopped && request == ack.request && generation == ack.generation;
    }
    auto Reset() {
        return [this](uint64_t) noexcept { ++resets; return true; };
    }
    auto Begin(uint64_t now = 110) { return transfer.Begin(selection, Transfer::Decision::Select, now); }
    void Neutral() {
        CHECK(Begin() == 1);
        CHECK(transfer.Revoke(1, aNonce, 120, Reset()));
        CHECK(!s.Bound() && resets == 1);
    }
    void Ready() {
        Neutral();
        CHECK(transfer.Accept(1, ack, 130));
        CHECK(!s.Bound());
    }
    bool Activate(uint64_t now = 140) {
        return transfer.Activate(1, selection, Transfer::Decision::Activate, now, Reset());
    }
};

static void TestTransfer() {
    using Stage = Transfer::Stage;
    for(int i=0;i<7;++i) {
        TransferFixture f;
        f.Ready();
        auto drift=[&](uint64_t at) noexcept {
            CHECK(f.s.Epoch()==bEpoch);
            switch(i) {
            case 0: f.authenticated=false; break;
            case 1: ++f.grant.selected.target.route; break;
            case 2: f.silent=false; break;
            case 3: f.stopped=false; break;
            case 4: ++f.ack.decoder; break;
            case 5: f.published=false; break;
            case 6: {
                f.silent=false;
                bool changed=false;
                CHECK(f.s.Bind(cIp,cNonce,at,changed,cEpoch)&&changed);
                break;
            }
            }
            return true;
        };
        CHECK(!f.transfer.Activate(1,f.selection,Transfer::Decision::Activate,140,drift));
        CHECK(f.transfer.State()==Stage::Fault);
        CHECK(!f.s.Renew(aNonce,141)&&!f.s.Renew(bNonce,141));
        if(i==6) CHECK(f.s.Epoch()==cEpoch&&f.s.Renew(cNonce,141));
        else CHECK(!f.s.Bound());
    }
    // The staged epoch is public before activation. Ordinary Bind cannot
    // claim it as a secret even after cancellation, timeout or destruction.
    for(int i=0;i<4;++i) {
        Fixture f;
        {
            PrimaryHandoff other(f.s);
            auto id=other.Prepare(f.Candidate(),110,true);
            CHECK(id);
            bool changed=false;
            CHECK(!f.s.Bind(cIp,bEpoch,111,changed,cEpoch)&&!changed);
            CHECK(!f.s.Bind(cIp,bNonce,111,changed,cEpoch)&&!changed);
            CHECK(f.s.Epoch()==aEpoch&&f.s.Renew(aNonce,112));
            if(i==0) CHECK(other.Cancel(*id,113));
            if(i==1) other.Poll(1000);
            if(i==2) CHECK(other.RevokeOld(*id,aNonce,120,f.Reset()));
        }
        bool changed=false;
        CHECK(!f.s.Bind(cIp,bEpoch,1001,changed,cEpoch)&&!changed);
        CHECK(!f.s.CanUseNewEpoch(bNonce)&&!f.s.CanUseNewEpoch(bEpoch));
        CHECK(!f.s.CanUseNewNonce(bNonce)&&!f.s.CanUseNewNonce(bEpoch));
        CHECK(f.s.Bind(cIp,cNonce,1002,changed,bEpoch)&&changed);
        CHECK(f.s.Epoch().empty()&&f.s.Renew(cNonce,1003));
    }
    {
        TransferFixture f;
        CHECK(!f.transfer.Begin(f.selection, Transfer::Decision::None, 110));
        f.selection.role = Transfer::Role::Companion;
        f.grant.selected = f.selection;
        CHECK(!f.Begin());
        f.selection.role = Transfer::Role::Primary;
        f.grant.selected = f.selection;
        f.authenticated = false;
        CHECK(!f.Begin());
        f.authenticated = true;
        f.silent = false;
        CHECK(!f.Begin());
        f.silent = true;
        ++f.grant.selected.target.session;
        CHECK(!f.Begin());
        CHECK(f.s.Epoch() == aEpoch && f.resets == 0);
    }
    {
        TransferFixture f;
        CHECK(f.Begin());
        ++f.grant.selected.target.route;
        CHECK(!f.transfer.Revoke(1, aNonce, 120, f.Reset()));
        CHECK(f.s.Epoch() == aEpoch && f.resets == 0);
        --f.grant.selected.target.route;
        CHECK(!f.Begin(121));
        ++f.selection.request;
        f.grant.selected = f.selection;
        f.grant.newNonce = cNonce;
        CHECK(!f.Begin(122)); // even an abandoned epoch cannot be re-proposed
        f.grant.newEpoch = cEpoch;
        CHECK(f.Begin(123) == 2);
        CHECK(!f.transfer.Stop(1, 124, f.Reset()));
        CHECK(f.transfer.Stop(2, 125, f.Reset()) && f.s.Epoch() == aEpoch);
    }
    {
        TransferFixture f;
        CHECK(f.Begin());
        CHECK(!f.transfer.Revoke(1, cNonce, 120, f.Reset()));
        CHECK(f.s.Epoch() == aEpoch && f.resets == 0);
    }
    {
        TransferFixture f;
        CHECK(f.Begin());
        CHECK(!f.transfer.Revoke(1, aNonce, 120, [](uint64_t) noexcept { return false; }));
        CHECK(f.transfer.State() == Stage::Fault && !f.s.Bound());
    }
    for (int i = 0; i < 6; ++i) {
        TransferFixture f;
        f.Ready();
        CHECK(f.Activate());
        f.ack.observed = 200;
        f.ack.deadline = 900;
        f.transfer.Poll(201, f.Reset());
        f.transfer.Poll(501, f.Reset());
        CHECK(f.transfer.State() == Stage::Active && f.s.Epoch() == bEpoch);
        switch (i) {
        case 0: ++f.ack.decoder; break;
        case 1: f.ack.observed = 199; break;
        case 2: f.ack.deadline = 901; break;
        case 3: f.authenticated = false; break;
        case 4: ++f.grant.selected.target.session; break;
        case 5: f.stopped = false; break;
        }
        f.transfer.Poll(502, f.Reset());
        CHECK(f.transfer.State() == Stage::Idle && !f.s.Bound() && f.resets == 3);
    }
    {
        TransferFixture f;
        f.Ready();
        CHECK(f.Activate());
        f.ack.observed = 501;
        f.ack.deadline = 900;
        f.transfer.Poll(501, f.Reset()); // readiness gap cannot be healed later
        CHECK(!f.s.Bound() && f.resets == 3);
    }
    for (int i = 0; i < 8; ++i) {
        TransferFixture f;
        f.Neutral();
        switch (i) {
        case 0: ++f.ack.target.phone; break;
        case 1: ++f.ack.target.session; break;
        case 2: ++f.ack.target.route; break;
        case 3: f.ack.epoch = cEpoch; break;
        case 4: f.ack.observed = 120; break;
        case 5: f.stopped = false; break;
        case 6: f.published = false; break;
        case 7: f.ack.ready = false; break;
        }
        CHECK(!f.transfer.Accept(1, f.ack, 130));
        CHECK(!f.s.Bound() && !f.s.Renew(aNonce, 140));
        CHECK(f.transfer.State() == Stage::Idle);
    }
    {
        TransferFixture f;
        f.Neutral();
        auto stale = f.ack;
        ++stale.generation;
        CHECK(!f.transfer.Accept(1, stale, 130));
        CHECK(f.transfer.State() == Stage::Neutral);
        f.transfer.Poll(1000, f.Reset());
        CHECK(!f.s.Bound() && f.transfer.State() == Stage::Idle);
    }
    {
        TransferFixture f;
        f.Ready();
        CHECK(!f.transfer.Activate(1, f.selection, Transfer::Decision::None, 140, f.Reset()));
        CHECK(!f.s.Bound());
    }
    {
        TransferFixture f;
        f.Ready();
        ++f.ack.decoder;
        CHECK(!f.Activate() && !f.s.Bound());
    }
    {
        TransferFixture f;
        f.Ready();
        CHECK(!f.Activate(500) && !f.s.Bound());
    }
    {
        TransferFixture f;
        f.Ready();
        CHECK(!f.Activate(129) && !f.s.Bound());
    }
    {
        TransferFixture f;
        f.Ready();
        CHECK(f.transfer.Stop(1, 131, f.Reset()));
        CHECK(!f.Activate() && !f.s.Bound());
    }
    {
        TransferFixture f;
        f.Ready();
        CHECK(f.Activate() && f.s.Epoch() == bEpoch && f.resets == 2);
        CHECK(!f.s.Renew(aNonce, 150));
        CHECK(f.transfer.Stop(1, 151, f.Reset()));
        CHECK(!f.s.Bound() && f.resets == 3 && !f.s.Renew(bNonce, 152));
    }
    {
        TransferFixture f;
        f.Ready();
        CHECK(f.Activate());
        f.silent = false;
        f.transfer.Poll(151, f.Reset());
        CHECK(!f.s.Bound() && f.resets == 3);
    }
    {
        TransferFixture f;
        f.Ready();
        CHECK(f.Activate());
        bool changed = false;
        CHECK(f.s.Bind(bIp, cNonce, 150, changed, cEpoch) && changed);
        CHECK(!f.transfer.Stop(1, 151, f.Reset()));
        CHECK(f.s.Epoch() == cEpoch && f.resets == 2);
    }
    {
        TransferFixture f;
        f.Ready();
        auto reset = [&f](uint64_t now) noexcept {
            CHECK(!f.transfer.Stop(1, now, f.Reset()));
            return false;
        };
        CHECK(!f.transfer.Activate(1, f.selection, Transfer::Decision::Activate, 140, reset));
        CHECK(!f.s.Bound() && f.transfer.State() == Stage::Fault);
    }
}

static void TestExclusiveAdmission(){
    ImuSession s;
    auto Cmd=[&](std::string verb,const std::string& ip,const std::string& nonce,uint64_t now,std::string epoch,bool local=true){
        return HandleImuSessionControl(s,verb+" "+ip+" "+nonce,local,now,epoch);
    };
    const std::string ex="BIND_IMU_SESSION_EXCLUSIVE",old="BIND_IMU_SESSION";
    CHECK(Cmd(ex,aIp,aNonce,100,aEpoch,false).reply=="ERROR:local-only"&&!s.Bound());
    CHECK(Cmd(ex,aIp,aNonce,100,"").reply=="ERROR:imu-session-mismatch"&&!s.Bound());
    CHECK(Cmd(ex,aIp,aNonce,100,aNonce).reply=="ERROR:imu-session-mismatch"&&!s.Bound());
    CHECK(Cmd(ex,aIp,aNonce,100,aEpoch).reset&&s.Exclusive()&&s.Epoch()==aEpoch);
    auto revision=s.AuthorityRevision();
    auto dup=Cmd(ex,aIp,aNonce,101,bEpoch);
    CHECK(dup.reply=="OK:IMU_SESSION_EXCLUSIVE_BOUND"&&!dup.reset&&s.AuthorityRevision()==revision&&s.Epoch()==aEpoch);
    CHECK(Cmd(old,bIp,bNonce,102,bEpoch).reply=="ERROR:imu-session-mismatch");
    CHECK(Cmd(ex,bIp,bNonce,102,bEpoch).reply=="ERROR:imu-session-mismatch");
    CHECK(Cmd(ex,bIp,aNonce,102,bEpoch).reply=="ERROR:imu-session-mismatch");
    CHECK(s.Exclusive()&&s.Epoch()==aEpoch&&s.AuthorityRevision()==revision);
    CHECK(HandleImuSessionControl(s,"UNBIND_IMU_SESSION "+bNonce,true,103).reply=="ERROR:imu-session-mismatch");
    CHECK(HandleImuSessionControl(s,"UNBIND_IMU_SESSION "+aNonce,true,104).reset&&!s.Bound()&&!s.Exclusive());
    CHECK(Cmd(ex,bIp,aNonce,105,bEpoch).reply=="ERROR:imu-session-mismatch");
    CHECK(Cmd(ex,bIp,aEpoch,105,bEpoch).reply=="ERROR:imu-session-mismatch");
    CHECK(Cmd(ex,bIp,bNonce,105,aEpoch).reply=="ERROR:imu-session-mismatch");
    CHECK(Cmd(ex,bIp,bNonce,105,bEpoch).reset&&s.Exclusive());
    CHECK(s.Expire(105+ImuSession::kTtlMs)&&!s.Bound());
    CHECK(Cmd(old,cIp,cNonce,6200,cEpoch).reset&&!s.Exclusive());
    CHECK(Cmd(ex,cIp,cNonce,6201,aEpoch).reply=="ERROR:imu-session-mismatch");
    CHECK(Cmd(ex,aIp,std::string(32,'0'),6201,aEpoch).reply=="ERROR:invalid-imu-session");
}
int main(){
    TestExclusiveAdmission();
    TestTransfer();
    using Phase=PrimaryHandoff::Phase;
    // A named lvalue and temporary both use the same safe lvalue overload.
    {
        Fixture f;auto g=f.Begin();
        SafeLvalueReset reset{&f.resets};
        CHECK(f.h.RevokeOld(g,aNonce,120,reset));
        CHECK(f.h.DecoderReady(f.Proof(g),122));
        CHECK(f.h.Activate(g,123,true,SafeLvalueReset{&f.resets}));
        CHECK(f.resets==2&&f.Allows(bIp,123)&&!f.Allows(aIp,123));
    }
    // Real lease checks before, during, and after the staged exchange.
    {
        Fixture f;auto g=f.Begin();
        CHECK(f.Allows(aIp,111)&&!f.Allows(bIp,111));
        CHECK(!f.h.Prepare(f.Candidate(),112,true));
        CHECK(!f.h.DecoderReady(f.Proof(g),113));
        CHECK(!f.h.Activate(g,114,true,f.Reset()));
        auto rev=f.s.AuthorityRevision();CHECK(f.s.Renew(aNonce,115));CHECK(f.s.AuthorityRevision()==rev);
        f.Revoke(g);
        CHECK(!f.Allows(aIp,121)&&!f.Allows(bIp,121));
        CHECK(f.h.DecoderReady(f.Proof(g),122));
        CHECK(!f.h.Activate(g,123,false,f.Reset()));
        CHECK(!f.Allows(bIp,123));
        CHECK(f.h.Activate(g,124,true,f.Reset()));
        CHECK(!f.Allows(aIp,124)&&f.Allows(bIp,124)&&!f.Allows(cIp,124));
        CHECK(f.s.Epoch()==bEpoch&&f.resets==2);
        CHECK(!f.s.Renew(aNonce,125)&&!f.s.Unbind(aNonce,125));
        CHECK(!f.h.Activate(g,125,true,f.Reset()));
    }
    // A -> B -> A requires a fresh nonce and epoch. Delayed B (or first A)
    // proof cannot complete the subsequent transaction despite same address.
    {
        Fixture f;auto g=f.Begin();f.Revoke(g);auto oldProof=f.Proof(g);
        CHECK(f.h.DecoderReady(oldProof,122));CHECK(f.h.Activate(g,123,true,f.Reset()));
        auto g2=f.h.Prepare({PrimaryHandoff::Role::Primary,aIp,cNonce,cEpoch,124,900},125,true);
        CHECK(g2&&*g2!=g);
        CHECK(f.h.RevokeOld(*g2,bNonce,126,f.Reset()));
        CHECK(!f.h.DecoderReady(oldProof,127));
        CHECK(f.h.DecoderReady({*g2,aIp,cEpoch,127,900,true},128));
        CHECK(!f.h.Activate(g,129,true,f.Reset()));
        CHECK(f.h.Activate(*g2,130,true,f.Reset()));
        CHECK(f.Allows(aIp,130)&&!f.Allows(bIp,130)&&f.s.Epoch()==cEpoch);
        CHECK(!f.s.Renew(aNonce,131)&&!f.s.Renew(bNonce,131));
    }
    // Companion / no approval / stale/future/long evidence / same IP.
    {
        Fixture f;auto c=f.Candidate();c.role=PrimaryHandoff::Role::Companion;
        CHECK(!f.h.Prepare(c,110,true));c=f.Candidate();
        CHECK(!f.h.Prepare(c,110,false));c.observed=111;CHECK(!f.h.Prepare(c,110,true));
        c=f.Candidate();c.deadline=110;CHECK(!f.h.Prepare(c,110,true));
        c=f.Candidate();c.deadline=5101;CHECK(!f.h.Prepare(c,110,true));
        c=f.Candidate();c.ip=aIp;CHECK(!f.h.Prepare(c,110,true));
        c=f.Candidate();c.epoch=aEpoch;CHECK(!f.h.Prepare(c,110,true));
        c=f.Candidate();c.nonce=std::string(32,'0');CHECK(!f.h.Prepare(c,110,true));
        CHECK(f.Allows(aIp,110)&&f.resets==0);
    }
    // Wrong old nonce and cancellation before revoke leave owner intact;
    // stale old callbacks cannot cancel or complete new generation.
    {
        Fixture f;auto g=f.Begin();CHECK(!f.h.RevokeOld(g,bNonce,111,f.Reset()));
        CHECK(f.Allows(aIp,111));CHECK(!f.h.Prepare(f.Candidate(),112,true));
        auto fresh=f.Candidate();fresh.nonce=cNonce;fresh.epoch=cEpoch;
        auto g2=f.h.Prepare(fresh,112,true);CHECK(g2&&*g2!=g);
        CHECK(!f.h.Cancel(g,113));CHECK(!f.h.RevokeOld(g,aNonce,114,f.Reset()));
        CHECK(f.h.Cancel(*g2,115));CHECK(f.Allows(aIp,115)&&f.resets==0);
    }
    // Invalid decoder identity, old sampled proof and expiry fail neutral.
    for(int i=0;i<5;++i){
        Fixture f;auto g=f.Begin();f.Revoke(g);auto p=f.Proof(g);
        switch(i){case 0:p.ip=aIp;break;case 1:p.epoch=aEpoch;break;case 2:p.observed=120;break;case 3:p.deadline=122;break;case 4:p.ready=false;break;}
        CHECK(!f.h.DecoderReady(p,122));CHECK(f.h.State()==Phase::Idle);
        CHECK(!f.h.Activate(g,123,true,f.Reset())&&!f.s.Bound());
    }
    {
        Fixture f;auto g=f.Begin();f.Revoke(g);CHECK(f.h.DecoderReady(f.Proof(g),122));
        CHECK(!f.h.Activate(g,800,true,f.Reset()));CHECK(!f.s.Bound());
    }
    {
        Fixture f;auto g=f.Begin();f.Revoke(g);f.h.Poll(1000);
        CHECK(f.h.State()==Phase::Idle&&!f.s.Bound());CHECK(!f.s.Renew(aNonce,1001));
    }
    {
        Fixture f;auto g=f.Begin();f.Revoke(g);CHECK(f.h.Cancel(g,121));
        CHECK(!f.s.Bound());CHECK(!f.h.DecoderReady(f.Proof(g),122));
    }
    // External competing owner and bind/unbind ABA never get overwritten.
    for(bool unbind:{false,true}){
        Fixture f;auto g=f.Begin();f.Revoke(g);CHECK(f.h.DecoderReady(f.Proof(g),122));
        bool changed=false;CHECK(f.s.Bind(cIp,cNonce,123,changed,cEpoch)&&changed);
        if(unbind)CHECK(f.s.Unbind(cNonce,124));
        CHECK(!f.h.Activate(g,125,true,f.Reset()));CHECK(f.s.Bound()!=unbind);
        if(!unbind)CHECK(f.Allows(cIp,125));
        CHECK(f.resets==1);
    }
    // A competing ordinary owner between Prepare and RevokeOld is fenced
    // even if it is later removed, so stale old nonce cannot revoke it.
    {
        Fixture f;auto g=f.Begin();bool changed=false;
        CHECK(f.s.Bind(cIp,cNonce,111,changed,cEpoch)&&changed);
        CHECK(!f.h.RevokeOld(g,aNonce,112,f.Reset()));
        CHECK(f.Allows(cIp,112)&&f.resets==0);
    }
    // Known retired same-role or cross-role identifiers fail preflight,
    // preserving the still-live old owner rather than failing after revoke.
    for(int collision=0;collision<4;++collision){
        Fixture f;bool changed=false;
        const auto oldSecret=collision==0?bNonce:collision==3?bEpoch:cNonce;
        const auto oldPublic=collision==1?bEpoch:collision==2?bNonce:cEpoch;
        CHECK(f.s.Bind(cIp,oldSecret,105,changed,oldPublic)&&changed);
        CHECK(f.s.Unbind(oldSecret,106));
        const auto currentSecret=std::string(32,'1');
        CHECK(f.s.Bind(aIp,currentSecret,107,changed,std::string(32,'2')));
        CHECK(!f.h.Prepare(f.Candidate(),110,true));
        CHECK(f.Allows(aIp,110)&&f.s.Renew(currentSecret,111)&&f.resets==0);
    }
    // The current public epoch is not an authentication nonce. Legitimate
    // idempotent renew remains valid; future optional epoch collisions keep
    // the legacy behavior (tracking can bind, but epoch is unknown).
    {
        Fixture f;bool changed=true;
        const auto revision=f.s.AuthorityRevision();
        CHECK(!f.s.CanUseNewNonce(aEpoch)&&!f.s.CanUseNewEpoch(aNonce));
        CHECK(!f.s.Bind(bIp,aEpoch,110,changed,bEpoch)&&!changed);
        CHECK(f.s.AuthorityRevision()==revision&&f.Allows(aIp,110));
        auto c=f.Candidate();c.nonce=aEpoch;
        CHECK(!f.h.Prepare(c,111,true));
        c=f.Candidate();c.epoch=aNonce;
        CHECK(!f.h.Prepare(c,112,true));
        CHECK(f.s.Bind(aIp,aNonce,113,changed,bEpoch)&&!changed&&f.s.Epoch()==aEpoch);
        CHECK(f.s.Renew(aNonce,114)&&!f.s.Renew(aEpoch,114));
        CHECK(f.s.Unbind(aNonce,115));
        CHECK(!f.s.Bind(bIp,aEpoch,116,changed,bEpoch)&&!changed);
        CHECK(f.s.Bind(bIp,bNonce,117,changed,aNonce)&&changed&&f.s.Epoch().empty());
        CHECK(f.s.Unbind(bNonce,118));
        CHECK(f.s.Bind(cIp,cNonce,119,changed,aEpoch)&&changed&&f.s.Epoch().empty());
    }
    // Expiration also retains the public-role history.
    {
        Fixture f;bool changed=true;
        CHECK(f.s.Expire(6100));
        CHECK(!f.s.Bind(bIp,aEpoch,6101,changed,bEpoch)&&!changed&&!f.s.Bound());
        CHECK(!f.s.CanUseNewNonce(aEpoch)&&!f.s.CanUseNewEpoch(aNonce));
    }
    // The independent handoff reservation budget permits exactly 4096
    // nonce/epoch pairs without consuming ordinary Bind capacity. Cancelled
    // public epochs remain blocked even at saturation.
    {
        ImuSession s;PrimaryHandoff h(s);
        auto id=[](unsigned n,char prefix){
            std::string v(32,prefix);
            for(unsigned i=0;i<8;++i){v[31-i]="0123456789abcdef"[n&15u];n>>=4;}
            return v;
        };
        bool changed=false;
        CHECK(s.Bind(aIp,aNonce,100,changed,aEpoch)&&changed);
        for(unsigned i=0;i<4096;++i) {
            auto g=h.Prepare({PrimaryHandoff::Role::Primary,bIp,id(i,'3'),id(i,'4'),110,1000},110,true);
            CHECK(g&&*g==static_cast<uint64_t>(i)+1);
            CHECK(h.Cancel(*g,110)&&s.Allows(s.Ip(),110)&&s.Epoch()==aEpoch);
        }
        CHECK(!h.Prepare({PrimaryHandoff::Role::Primary,bIp,id(4096,'3'),id(4096,'4'),111,1000},111,true));
        CHECK(h.State()==PrimaryHandoff::Phase::Idle&&s.Epoch()==aEpoch);
        CHECK(!s.CanUseNewNonce(id(0,'4'))&&!s.CanUseNewEpoch(id(4095,'3')));
        CHECK(!s.Bind(cIp,id(0,'4'),112,changed,cEpoch)&&!changed);
        CHECK(s.Bind(aIp,aNonce,113,changed,aEpoch)&&!changed&&s.Renew(aNonce,114));
        CHECK(s.Bind(cIp,cNonce,115,changed,cEpoch)&&changed&&s.Epoch()==cEpoch);
        CHECK(s.Renew(cNonce,116));
    }
    // Exact 4096 entry cap: never evict history, never sacrifice a live
    // owner to an impossible handoff, keep same-secret renew operational.
    {
        ImuSession s;PrimaryHandoff h(s);
        auto id=[](unsigned n,char prefix){
            std::string v(32,prefix);
            for(unsigned i=0;i<8;++i){v[31-i]="0123456789abcdef"[n&15u];n>>=4;}
            return v;
        };
        bool changed=false;
        for(unsigned i=0;i<4096;++i) {
            CHECK(s.Bind(aIp,id(i,'1'),100+i,changed,id(i,'2'))&&changed);
            CHECK(s.Epoch()==id(i,'2'));
        }
        const uint64_t now=4196;
        CHECK(!s.CanUseNewNonce(id(4096,'1'))&&!s.CanUseNewEpoch(id(4096,'2')));
        CHECK(!s.CanUseNewNonce(id(0,'2'))&&!s.CanUseNewEpoch(id(0,'1')));
        CHECK(!s.Bind(bIp,id(4096,'1'),now,changed,id(4096,'2'))&&!changed);
        CHECK(!h.Prepare({PrimaryHandoff::Role::Primary,bIp,id(4096,'1'),id(4096,'2'),now,now+100},now,true));
        CHECK(s.IpText()==aIp&&s.Allows(s.Ip(),now));
        CHECK(s.Bind(aIp,id(4095,'1'),now+1,changed,id(4096,'2'))&&!changed);
        CHECK(s.Renew(id(4095,'1'),now+2)&&s.Epoch()==id(4095,'2'));
    }
    // The legacy LeftMs accepts an earlier tick, but staged handoff must
    // test actual timestamp-bounded Allows before preparing/revoking.
    {
        Fixture f;auto c=f.Candidate();c.observed=10;c.deadline=300;
        CHECK(f.s.LeftMs(11)>0&&!f.Allows(aIp,11));
        CHECK(!f.h.Prepare(c,11,true));CHECK(f.s.Bound()&&f.resets==0);
        auto g=f.Begin();CHECK(!f.h.RevokeOld(g,aNonce,12,f.Reset()));
        CHECK(f.s.Bound()&&f.resets==0);
    }
    // False means neutral/reset publication was not actually confirmed.
    // Retire this transaction coordinator, never admit the new owner.
    {
        Fixture f;auto g=f.Begin();
        auto failed=[&](uint64_t) noexcept {++f.resets;return false;};
        CHECK(!f.h.RevokeOld(g,aNonce,120,failed));
        CHECK(!f.s.Bound()&&f.h.State()==Phase::ResetFailed);
        CHECK(!f.h.DecoderReady(f.Proof(g),122));
        CHECK(!f.h.Activate(g,123,true,f.Reset()));
        CHECK(!f.h.Cancel(g,124));f.h.Poll(125);
        CHECK(f.h.State()==Phase::ResetFailed&&f.resets==1);
    }
    {
        Fixture f;auto g=f.Begin();f.Revoke(g);
        CHECK(f.h.DecoderReady(f.Proof(g),122));
        auto failed=[&](uint64_t) noexcept {++f.resets;return false;};
        CHECK(!f.h.Activate(g,123,true,failed));
        CHECK(!f.s.Bound()&&!f.Allows(aIp,123)&&!f.Allows(bIp,123));
        CHECK(f.h.State()==Phase::ResetFailed&&f.resets==2);
        CHECK(!f.s.Renew(aNonce,124)&&!f.s.Renew(bNonce,124));
        CHECK(!f.h.Activate(g,124,true,f.Reset()));
    }
    // A buggy reset may reenter ordinary lease authority under the owner
    // mutex. Never absorb its new revision, even if it leaves it unbound.
    for(bool unbind:{false,true}){
        Fixture f;auto g=f.Begin();
        auto competing=[&](uint64_t now) noexcept {
            bool changed=false;CHECK(f.s.Bind(cIp,cNonce,now,changed,cEpoch)&&changed);
            if(unbind) CHECK(f.s.Unbind(cNonce,now));
            return true;
        };
        CHECK(!f.h.RevokeOld(g,aNonce,120,competing));
        CHECK(f.h.State()==Phase::ResetFailed&&f.s.Bound()!=unbind);
        if(!unbind) CHECK(f.Allows(cIp,121));
        CHECK(!f.h.DecoderReady(f.Proof(g),122));
    }
    for(bool unbind:{false,true}){
        Fixture f;auto g=f.Begin();f.Revoke(g);
        CHECK(f.h.DecoderReady(f.Proof(g),122));
        auto competing=[&](uint64_t now) noexcept {
            bool changed=false;CHECK(f.s.Bind(cIp,cNonce,now,changed,cEpoch)&&changed);
            if(unbind) CHECK(f.s.Unbind(cNonce,now));
            return true;
        };
        CHECK(!f.h.Activate(g,123,true,competing));
        CHECK(f.h.State()==Phase::ResetFailed&&f.s.Bound()!=unbind);
        if(!unbind) CHECK(f.Allows(cIp,124));
        CHECK(!f.s.Renew(bNonce,124));
    }
    // Erroneous coordinator reentry is rejected rather than clearing
    // candidate storage underneath the outer reset invocation.
    {
        Fixture f;auto g=f.Begin();
        auto reentrant=[&](uint64_t now) noexcept {
            CHECK(!f.h.Cancel(g,now));
            f.h.Poll(now);
            return true;
        };
        CHECK(f.h.RevokeOld(g,aNonce,120,reentrant));
        CHECK(f.h.DecoderReady(f.Proof(g),122));
        CHECK(f.h.Activate(g,123,true,reentrant));
        CHECK(f.Allows(bIp,124));
    }
    // Exact unsigned TTL arithmetic boundary for the staged commit as well as
    // ordinary Bind/Renew. The old primary remains revoked on overflow refusal.
    for(bool overflow:{false,true}) {
        ImuSession s;PrimaryHandoff h(s);bool changed=false;unsigned resets=0;
        const uint64_t maximum=(std::numeric_limits<uint64_t>::max)();
        const uint64_t latest=maximum-ImuSession::kTtlMs;
        const uint64_t base=latest-1000;
        CHECK(s.Bind(aIp,aNonce,base,changed,aEpoch)&&changed);
        const auto revision=s.AuthorityRevision();
        CHECK(!s.Renew(aNonce,base-1)&&s.AuthorityRevision()==revision);
        auto generation=h.Prepare({PrimaryHandoff::Role::Primary,bIp,bNonce,bEpoch,base+1,latest+50},base+10,true);
        CHECK(generation);
        auto reset=[&](uint64_t) noexcept {++resets;return true;};
        CHECK(h.RevokeOld(*generation,aNonce,base+20,reset)&&!s.Bound());
        CHECK(h.DecoderReady({*generation,bIp,bEpoch,base+30,latest+50,true},base+30));
        CHECK(h.Activate(*generation,latest+(overflow?1:0),true,reset)==!overflow);
        CHECK(resets==(overflow?1u:2u));
        if(overflow){CHECK(!s.Bound());}
        else{
            CHECK(s.Bound()&&s.Epoch()==bEpoch&&s.LeftMs(maximum-1)==1);
            CHECK(s.Expire(maximum)&&!s.Bound());
        }
        CHECK(!s.Bind(aIp,aNonce,latest+1,changed,aEpoch));
    }

    // Clock regression invalidates staged candidate rather than extending it.
    {
        Fixture f;auto g=f.Begin();f.Revoke(g);CHECK(!f.h.DecoderReady(f.Proof(g),119));
        CHECK(!f.s.Bound()&&f.h.State()==Phase::Idle);
    }
    std::cout<<"primary handoff synthetic lease tests PASS\n";
}
