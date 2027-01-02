#include "../driver_vrfusion/src/fbt_calibration.h"
#include <cassert>
#include <limits>
using namespace vrfusion;
struct Point { float x,y,z,w; };
static FbtAutoPose StandingPose() {
    FbtAutoPose f{};
    f.head={0,1.65f,0};
    f.joints={{{0,.90f,0},{0,1.20f,0},{-.12f,.03f,0},{.12f,.03f,0},
        {-.12f,.49f,0},{.12f,.49f,0},{-.46f,1.40f,0},{.46f,1.40f,0}}};
    f.proximal={{{0,1.20f,0},{0,1.40f,0},{-.12f,.10f,0},{.12f,.10f,0},
        {-.12f,.90f,0},{.12f,.90f,0},{-.20f,1.40f,0},{.20f,1.40f,0}}};
    return f;
}
int main() {
    const auto physical=StandingPose();
    assert(ValidFbtAutoTpose(physical,false)&&ValidFbtAutoTpose(physical,true));
    FbtProfile p{1,2,3,4,5,6,7,8};
    assert(ParseFbtProfile("0,10,20,30,40,50,60,100", p));
    assert(p[7] == 100 && FormatFbtProfile(p) == "0,10,20,30,40,50,60,100");
    auto saved = p;
    for (const char* bad : {"1,2,3,4,5,6,7", "1,2,3,4,5,6,7,101", "1,2,3,4,5,6,7,-1", "1,2,3,4,5,6,7,8,9", "1,2,3,4,5,6,7,8xx"}) {
        assert(!ParseFbtProfile(bad,p)); assert(p == saved);
    }
    Point a{0,0,0,1}, b{0,.4f,0,1};
    assert(FbtPoint(a,b,25).y > .0999f && FbtPoint(a,b,25).y < .1001f);
    assert(FbtPoint(a,b,0).y == 0 && FbtPoint(a,b,100).y == b.y);
    assert(FbtPoint(a,a,100).y == 0);
    FbtAuto cal;
    FbtLengths lengths{.20f,.30f,.15f,.15f,.40f,.35f,.28f,.30f};
    cal.Begin(1000);
    for (int i=0;i<12;i++) assert(!cal.Observe(1000+i*33,true,lengths,p,physical));
    assert(!cal.Observe(1400,false,lengths,p,physical));
    assert(p==saved);
    for(int i=0;i<23;i++) assert(!cal.Observe(1433+i*33,true,lengths,p,physical));
    assert(cal.Observe(1433+23*33,true,lengths,p,physical));
    assert(cal.status==FbtStatus::Ready);
    assert(p[0]==saved[0] && p[1]==27 && p[2]==saved[2] && p[3]==saved[3] && p[4]==25 && p[5]==29 && p[6]==29 && p[7]==27);
    cal.Begin(3000); saved=p;
    lengths[6]=std::numeric_limits<float>::quiet_NaN();
    for(int i=0;i<40;i++) assert(!cal.Observe(3000+i*33,true,lengths,p,physical));
    cal.Tick(18000);
    assert(cal.status==FbtStatus::Timeout && saved==p);
    cal.Begin(20000); lengths[6]=.28f; lengths[2]=0.0f;
    for(int i=0;i<23;i++) assert(!cal.Observe(20000+i*33,true,lengths,p,physical));
    lengths[4]=.49f;
    assert(!cal.Observe(21000,true,lengths,p,physical));
    assert(cal.count==1 && saved==p);

    // Explicit, role-ordered avatar measurements. Invalid profile never mutates output.
    FbtAvatarTargets targets{};
    const std::string code="VRFAV1:0,550,0,800,-100,30,100,30,-100,350,100,350,-300,820,300,820";
    assert(ParseFbtAvatarTargets(code,targets));
    const auto targetCopy=targets;
    assert(!ParseFbtAvatarTargets(code+",10",targets));
    assert(!ParseFbtAvatarTargets("VRFAV2:0,550",targets));
    assert(!ParseFbtAvatarTargets("VRFAV1:0,550,0,800,-100,30,100,30,-100,350,100,350,300,820,-300,820",targets));
    assert(targets[6].x==targetCopy[6].x);
    // Synthetic camera frame (units of head-to-foot height), 90° yaw to exercise anatomical X.
    std::array<FbtPoint3,8> joints{{{0,.50f,0},{0,.70f,0},{0,0,-.10f},{0,0,.10f},{0,.30f,-.10f},{0,.30f,.10f},{0,.82f,-.40f},{0,.82f,.40f}}};
    std::array<FbtPoint3,8> proximal{{{0,.70f,0},{0,.90f,0},{0,.06f,-.10f},{0,.06f,.10f},{0,.50f,-.10f},{0,.50f,.10f},{0,.82f,-.20f},{0,.82f,.20f}}};
    FbtAvatarPose pose{};
    assert(FbtNormalisePose({0,1,0},{0,.50f,0},{0,.82f,-.20f},{0,.82f,.20f},joints,proximal,pose));
    auto squat=joints; squat[4].x=.3f;
    assert(!FbtNormalisePose({0,1,0},{0,.50f,0},{0,.82f,-.20f},{0,.82f,.20f},squat,proximal,pose));
    FbtProfile fitProfile{};
    auto fit=FitFbtAvatar(targets,pose,fitProfile);
    assert(fit.limited==0 && fit.errorPermille<=2);
    assert((fitProfile==FbtProfile{25,50,50,50,25,25,50,50}));
    auto limited=targets; limited[2].y=-.01f;
    fit=FitFbtAvatar(limited,pose,fitProfile);
    assert((fit.limited&(1u<<2)) && fitProfile[2]==0 && fit.errorPermille==10);
    // Avatar mode needs all joints and keeps prior settings on a gross mismatch.
    FbtAuto avatar;
    FbtLengths all{.20f,.20f,.06f,.06f,.20f,.20f,.20f,.20f};
    avatar.BeginAvatar(30000, targets);
    saved=p;
    for(int i=0;i<24;i++) assert(!avatar.Observe(30000+i*33,true,all,p,physical,nullptr));
    assert(p==saved);
    for(int i=0;i<23;i++) assert(!avatar.Observe(31000+i*33,true,all,p,physical,&pose));
    assert(avatar.Observe(31000+23*33,true,all,p,physical,&pose));
    assert(avatar.status==FbtStatus::Ready && p[2]==50 && p[6]==50);
    avatar.BeginAvatar(34000, limited);
    for(int i=0;i<23;i++) assert(!avatar.Observe(34000+i*33,true,all,p,physical,&pose));
    assert(avatar.Observe(34000+23*33,true,all,p,physical,&pose));
    assert(avatar.status==FbtStatus::FitLimited && p[2]==0 && avatar.fit.errorPermille==10);
    auto badFit=targets; badFit[6].x=-.85f;
    saved=p;
    avatar.BeginAvatar(37000,badFit);
    for(int i=0;i<24;i++) assert(!avatar.Observe(37000+i*33,true,all,p,physical,&pose));
    assert(avatar.status==FbtStatus::BadFit && avatar.fit.errorPermille>180 && p==saved);

    // Actual owned auto capture: identity is independent of host tick, and
    // delayed processing cannot lend an older frame or extend the deadline.
    KinectActiveRoute owner{};owner.slot=1;owner.epoch.fill('a');
    auto foreign=owner;foreign.epoch.fill('b');
    FbtCaptureSequence autoSeq;
    FbtAuto owned;FbtProfile prior{1,2,3,4,5,6,7,8},ownedProfile=prior;
    const auto firstAuto=autoSeq.Next();owned.Begin(40000,owner,firstAuto);
    assert(owned.CaptureGeneration(owner)==firstAuto&&!owned.CaptureGeneration(foreign));
    auto observe=[&](uint64_t gen,uint64_t sample,uint64_t now,const KinectActiveRoute& route){return owned.ObserveOwned(route,gen,sample,now,true,all,ownedProfile,physical);};
    assert(!observe(firstAuto,0,40000,owner)&&!observe(firstAuto,39999,40000,owner)&&!observe(firstAuto,40001,40000,owner));
    assert(owned.count==0&&ownedProfile==prior);
    assert(!observe(firstAuto,40000,40000,owner)&&owned.count==1);
    const auto secondAuto=autoSeq.Next();owned.BeginAvatar(40000,targets,owner,secondAuto);
    assert(!observe(firstAuto,40000,40001,owner)&&!observe(secondAuto,40000,40001,foreign)&&owned.count==0);
    owned={};const auto thirdAuto=autoSeq.Next();owned.Begin(40000,owner,thirdAuto);
    assert(!observe(secondAuto,40000,40001,owner)&&owned.count==0);
    assert(!observe(thirdAuto,40000,40010,owner)&&owned.count==1);
    assert(!observe(thirdAuto,40000,40020,owner)&&owned.count==1); // duplicate cannot become a new anchor
    assert(!observe(thirdAuto,40401,40410,owner)&&owned.count==1&&owned.first==40401); // acquisition gap, not processing gap
    for(unsigned i=1;i<23;++i)assert(!observe(thirdAuto,40401+i*33,40900+i*33,owner));
    assert(observe(thirdAuto,40401+23*33,40900+23*33,owner)&&owned.status==FbtStatus::Ready);
    ownedProfile=prior;owned.Begin(60000,owner,autoSeq.Next());
    auto deadlineGen=owned.generation;
    assert(!observe(deadlineGen,74999,74999,owner)&&owned.count==1);
    assert(!observe(deadlineGen,74999,75000,owner)&&owned.status==FbtStatus::Timeout&&ownedProfile==prior);
    owned.Begin(80000,owner,autoSeq.Next());deadlineGen=owned.generation;
    assert(!observe(deadlineGen,95000,95000,owner)&&owned.status==FbtStatus::Timeout&&owned.count==0);
    // Last otherwise-eligible sample arrived before 15s, but processing hit
    // the deadline: no profile publication. The 14999 case still commits.
    for(uint64_t processing:{114999ULL,115000ULL}) {
        ownedProfile=prior;owned.Begin(100000,owner,autoSeq.Next());deadlineGen=owned.generation;
        for(unsigned i=0;i<23;++i)assert(!observe(deadlineGen,114200+i*33,114200+i*33,owner));
        const bool completed=observe(deadlineGen,114200+23*33,processing,owner);
        assert(completed==(processing==114999));
        if(processing==115000)assert(owned.status==FbtStatus::Timeout&&ownedProfile==prior);
    }
    ownedProfile=prior;owned.BeginAvatar(120000,targets,owner,autoSeq.Next());deadlineGen=owned.generation;
    for(unsigned i=0;i<23;++i)assert(!owned.ObserveOwned(owner,deadlineGen,120000+i*33,120005+i*33,true,all,ownedProfile,physical,&pose));
    assert(owned.ObserveOwned(owner,deadlineGen,120000+23*33,120005+23*33,true,all,ownedProfile,physical,&pose));
    assert(owned.status==FbtStatus::Ready&&ownedProfile[2]==50&&ownedProfile[6]==50);
    FbtCaptureSequence exhaustedAuto{UINT64_MAX-1};assert(exhaustedAuto.Next()==UINT64_MAX&&!exhaustedAuto.Next()&&!exhaustedAuto.Next());

    // Real T-pose geometry: inward/crossed/parallel elbows and horizontal
    // thighs can have plausible stable lengths but fail the physical posture.
    {
        auto mirrored=physical;mirrored.mirror=true;
        mirrored.head.x=-mirrored.head.x;
        for(auto& q:mirrored.joints)q.x=-q.x;
        for(auto& q:mirrored.proximal)q.x=-q.x;
        assert(ValidFbtAutoTpose(mirrored,false));
        assert(!CoherentFbtAutoPose(mirrored,physical,false));
        auto feetMissing=physical;
        feetMissing.joints[2].x=feetMissing.proximal[3].z=std::numeric_limits<float>::quiet_NaN();
        assert(ValidFbtAutoTpose(feetMissing,false)&&!ValidFbtAutoTpose(feetMissing,true));
        auto crossed=physical;crossed.joints[6].x=.06f;crossed.joints[7].x=-.06f;
        auto parallel=physical;parallel.joints[7].x=-.06f;
        auto sitting=physical;sitting.joints[4].y=.90f;sitting.joints[4].z=.41f;
        sitting.joints[5].y=.90f;sitting.joints[5].z=.41f;
        auto sideways=physical;
        for(auto& q:sideways.joints){q.z=q.x;q.x=0;}
        for(auto& q:sideways.proximal){q.z=q.x;q.x=0;}
        auto leaning=physical;leaning.joints[1].z=.45f;leaning.proximal[0].z=.45f;
        auto rear=physical;rear.head.x=-rear.head.x;rear.head.z=-rear.head.z;
        for(auto& q:rear.joints){q.x=-q.x;q.z=-q.z;}
        for(auto& q:rear.proximal){q.x=-q.x;q.z=-q.z;}
        assert(!ValidFbtAutoTpose(rear,false)); // genuine rear, not SDK role swap
        auto rearMirrored=rear;rearMirrored.mirror=true;rearMirrored.head.x=-rearMirrored.head.x;
        for(auto& q:rearMirrored.joints)q.x=-q.x;
        for(auto& q:rearMirrored.proximal)q.x=-q.x;
        assert(!ValidFbtAutoTpose(rearMirrored,false));
        auto swapped=physical;swapped.swapped=true;
        auto invalid=physical;invalid.head.y=std::numeric_limits<float>::infinity();
        FbtAuto gated;FbtProfile result=prior;
        uint64_t start=130000;
        for(const auto& bad:{crossed,parallel,sitting,sideways,leaning,rear,rearMirrored,swapped,invalid}){
            assert(!ValidFbtAutoTpose(bad,false));
            gated.Begin(start);
            for(unsigned i=0;i<24;i++)assert(!gated.Observe(start+i*33,true,all,result,bad));
            assert(gated.count==0&&gated.status==FbtStatus::Sampling&&result==prior);
            start+=2000;
        }
        // Translating the whole valid pose leaves every measured segment
        // length invariant; calibration must still wait for a stable window.
        auto moved=physical;moved.head.x+=.10f;
        for(auto& q:moved.joints)q.x+=.10f;
        for(auto& q:moved.proximal)q.x+=.10f;
        assert(ValidFbtAutoTpose(moved,false)&&!CoherentFbtAutoPose(moved,physical,false));
        gated.Begin(start);
        for(unsigned i=0;i<30;i++){
            assert(!gated.Observe(start+i*33,true,all,result,i%2?moved:physical));
            assert(gated.count==1&&result==prior);
        }
        // Changing the mirror mapping also starts a fresh window.
        assert(!gated.Observe(start+30*33,true,all,result,mirrored)&&gated.count==1);
        for(unsigned i=1;i<23;i++)assert(!gated.Observe(start+(30+i)*33,true,all,result,mirrored));
        assert(gated.Observe(start+53*33,true,all,result,mirrored));
        assert(gated.status==FbtStatus::Ready&&gated.count==24);
        assert(result[0]==prior[0]&&result[2]==prior[2]&&result[3]==prior[3]);
        // Foot/ankle absence does not prevent body-only auto length fitting.
        gated.Begin(start+3000);result=prior;
        for(unsigned i=0;i<23;i++)assert(!gated.Observe(start+3000+i*33,true,all,result,feetMissing));
        assert(gated.Observe(start+3000+23*33,true,all,result,feetMissing)&&gated.status==FbtStatus::Ready);
    }

    // Independent XYZ profile has exact 24-value format, signed cm, and bounded vector length.
    FbtOffsets offsets{};
    offsets[0]={-12,5,8}; offsets[7]={20,0,-15};
    const auto offsetCode=FormatFbtOffsets(offsets);
    FbtOffsets decoded{};
    assert(ParseFbtOffsets(offsetCode,decoded)&&decoded==offsets);
    assert(!ParseFbtOffsets(offsetCode+",0",decoded)&&decoded==offsets);
    assert(!ParseFbtOffsets("0,0,0",decoded)&&decoded==offsets);
    auto illegal=offsets; illegal[1]={21,0,0};
    assert(!ParseFbtOffsets(FormatFbtOffsets(illegal),decoded)&&decoded==offsets);
    illegal[1]={20,20,20};
    assert(!ParseFbtOffsets(FormatFbtOffsets(illegal),decoded)&&decoded==offsets);
    FbtFrame body{};
    assert(BuildFbtFrame({.3f,0,0},{0,.4f,0},body));
    bool applied=false;
    auto pos=ApplyFbtOffset({1,2,3},{10,-5,15},body,true,applied);
    auto close=[](float a,float b){return std::abs(a-b)<.0001f;};
    assert(applied&&close(pos.x,1.1f)&&close(pos.y,1.95f)&&close(pos.z,2.85f));
    auto mirroredOffset=ApplyFbtOffset({1,2,3},{10,-5,15},body,true,applied,true);
    assert(applied&&close(mirroredOffset.x,-pos.x)&&close(mirroredOffset.y,pos.y)&&close(mirroredOffset.z,pos.z));
    mirroredOffset=ApplyFbtOffset({1,2,3},{10,-5,15},body,false,applied,true);
    assert(!applied&&close(mirroredOffset.x,-1)&&close(mirroredOffset.y,2)&&close(mirroredOffset.z,3));
    pos=ApplyFbtOffset({1,2,3},{10,-5,15},body,false,applied);
    assert(!applied&&pos.x==1&&pos.y==2&&pos.z==3);
    pos=ApplyFbtOffset({1,2,3},{0,0,0},body,true,applied);
    assert(!applied&&pos.x==1&&pos.y==2&&pos.z==3);
    assert(!BuildFbtFrame({.3f,0,0},{.4f,0,0},body));
    assert(!BuildFbtFrame({0,0,0},{0,.4f,0},body));
    // 90° turn maintains the anatomical right axis; roll maintains orthonormal lengths.
    FbtFrame turned{},rolled{};
    assert(BuildFbtFrame({0,0,.3f},{0,.4f,0},turned));
    pos=ApplyFbtOffset({}, {10,0,0},turned,true,applied);
    assert(applied&&close(pos.z,.1f)&&close(pos.x,0));
    assert(BuildFbtFrame({.212132f,.212132f,0},{-.282843f,.282843f,0},rolled));
    pos=ApplyFbtOffset({}, {10,0,0},rolled,true,applied);
    assert(applied&&close(pos.x,.0707107f)&&close(pos.y,.0707107f));
    FbtFrame rear{};
    assert(BuildFbtFrame({-.3f,0,0},{0,.4f,0},rear));
    pos=ApplyFbtOffset({}, {10,0,0},rear,true,applied);
    assert(applied&&close(pos.x,-.1f));
    // Lowered right and left upper arms rotate the local correction alongside their measured limb.
    FbtFrame armR{},armL{};
    assert(SwingFbtFrame(body,body.right,{0,-.3f,0},armR));
    assert(SwingFbtFrame(body,FbtMul(body.right,-1.f),{0,-.3f,0},armL));
    pos=ApplyFbtOffset({}, {10,0,0},armR,true,applied);
    assert(applied&&close(pos.y,-.1f)&&close(pos.x,0));
    pos=ApplyFbtOffset({}, {10,0,0},armL,true,applied);
    assert(applied&&close(pos.y,.1f)&&close(pos.x,0));
    assert(!SwingFbtFrame(body,body.right,{-.3f,0,0},armR));
    assert(!SwingFbtFrame(body,body.right,{0,0,0},armR));
    // A bend rotates the correction but keeps its physical magnitude.
    FbtFrame knee{}; assert(SwingFbtFrame(body,body.up,{0,.2f,.2f},knee));
    pos=ApplyFbtOffset({}, {0,20,15},knee,true,applied);
    assert(applied&&close(std::sqrt(FbtDot(pos,pos)),.25f));

    // Freeze captures actual T-pose joints, not the adjusted position, and is session-only.
    FbtFreezeFrame frame{};
    frame.joints=joints; frame.proximal=proximal; frame.axes.fill(body);
    for(auto& q:frame.proximalOrientation) q={std::sqrt(.5),0,std::sqrt(.5),0};
    // The test pose is a 90° yaw fixture, but axes may be set independently here; all are unit bases.
    assert(ValidFreezeFrame(frame));
    // A stationary T-pose must not freeze a flipping legacy or proximal
    // orientation, nor an inconsistent signed XYZ basis. Exercise both
    // explicit full-desktop capture and ordinary body-only capture.
    auto stable=frame;
    stable.desktopValid=true;stable.desktopMask=7;
    stable.desktop[0]={{0,1.7f,0},{1,0,0,0}};
    stable.desktop[1]={{-.65f,1.4f,0},{1,0,0,0}};
    stable.desktop[2]={{.65f,1.4f,0},{1,0,0,0}};
    for(bool full:{false,true})for(int kind=0;kind<3;++kind) {
        auto flipped=stable;
        if(kind==0)flipped.legacyOrientation[6]={0,0,1,0};
        if(kind==1)flipped.proximalOrientation[7]={std::sqrt(.5),0,-std::sqrt(.5),0};
        if(kind==2)assert(BuildFbtFrame(FbtMul(body.right,-1),body.up,flipped.axes[2]));
        assert(ValidFreezeFrame(flipped)); // valid separately, unstable together
        FbtFreeze unstable;unstable.Begin(900000,full);
        for(unsigned i=0;i<40;++i) {
            assert(!unstable.Observe(900000+i*33,true,i%2?flipped:stable));
            assert(unstable.status==FbtFreezeStatus::Capturing&&unstable.count==1&&unstable.desktopCount==1);
        }
        // A genuine stable replacement starts a fresh window and commits
        // without changing the existing body/desktop sample count or dwell.
        const unsigned needed=full?6:24;
        for(unsigned i=0;i<needed;++i)
            assert(unstable.Observe(900000+(40+i)*33,true,stable)==(i+1==needed));
        assert(unstable.status==FbtFreezeStatus::Frozen&&unstable.count==needed&&unstable.DesktopAvailable());
    }
    // Quaternion sign is representation only; small rotations and legal
    // norm drift still fit the original tolerance, including signed axes.
    auto slight=stable;
    const double angle=5.0*3.14159265358979323846/180.0;
    slight.legacyOrientation[6]={-std::cos(angle/2),0,-std::sin(angle/2),0};
    for(auto& q:slight.proximalOrientation){q.w=-q.w*.996;q.y=-q.y*.996;}
    for(auto& desktop:slight.desktop)desktop.orientation.w=-1;
    assert(BuildFbtFrame(FbtAdd(FbtMul(body.right,float(std::cos(angle))),FbtMul(body.forward,float(std::sin(angle)))),body.up,slight.axes[2]));
    assert(ValidFreezeFrame(slight));
    for(bool full:{false,true}) {
        FbtFreeze steady;steady.Begin(910000,full);
        const unsigned needed=full?6:24;
        for(unsigned i=0;i<needed;++i)
            assert(steady.Observe(910000+i*33,true,i%2?slight:stable)==(i+1==needed));
        assert(steady.status==FbtFreezeStatus::Frozen&&steady.count==needed&&steady.DesktopAvailable());
    }
    // Small adjacent rotations cannot accumulate unbounded drift: stability
    // always uses the same reference until a true new window is started.
    FbtFreeze drifting;drifting.Begin(920000);
    for(unsigned i=0;i<5;++i) {
        auto rotated=stable;rotated.legacyOrientation[0]={std::cos(i*angle/2),0,std::sin(i*angle/2),0};
        assert(!drifting.Observe(920000+i*33,true,rotated));
    }
    assert(drifting.count==1&&drifting.first==920000+4*33);
    FbtFreeze freeze;
    freeze.Begin(100000);
    assert(!freeze.Observe(99999,true,frame)); // frame acquired before request is not counted.
    for(int i=0;i<10;i++) assert(!freeze.Observe(100000+i*33,true,frame));
    auto displaced=frame; displaced.joints[6].x+=.09f; displaced.proximal[6].x+=.09f;
    assert(!freeze.Observe(100350,true,displaced)&&freeze.count==1);
    assert(!freeze.Observe(100390,false,frame)&&freeze.count==0);
    for(int i=0;i<23;i++) assert(!freeze.Observe(100500+i*33,true,frame));
    assert(freeze.Observe(100500+23*33,true,frame)&&freeze.status==FbtFreezeStatus::Frozen);
    assert(freeze.count==24 && freeze.LeftMs(freeze.frozenAt)==kFbtFreezeHoldMs);
    FbtProfile heldProfile{};FbtOffsets heldOffsets{};FbtFrozenPose held{};
    assert(freeze.Resolve(0,heldProfile,heldOffsets,held)&&close(held.position.y,.5f)&&held.orientation.w==1);
    heldProfile[0]=50;heldOffsets[0]={10,0,0};
    assert(freeze.Resolve(0,heldProfile,heldOffsets,held)&&close(held.position.y,.6f)&&close(held.position.x,.1f)&&close(float(held.orientation.y),float(std::sqrt(.5))));
    assert(!freeze.Observe(freeze.frozenAt+20,true,displaced)); // Live samples cannot change hold.
    FbtFrozenPose old=held;assert(freeze.Resolve(0,heldProfile,heldOffsets,held)&&close(old.position.x,held.position.x)&&close(old.position.y,held.position.y));
    assert(!freeze.Resolve(8,heldProfile,heldOffsets,held));
    FbtProfile previewSaved{},draft{};FbtOffsets zero{},xyz{};FbtPreviewDeltas diffs{};
    FbtPreviewRequest req{};
    auto payload=std::string("42 18 ")+FormatFbtProfile(previewSaved)+" "+FormatFbtOffsets(zero)+" "+FormatFbtProfile(draft)+" "+FormatFbtOffsets(xyz);
    assert(ParseFbtPreviewRequest(payload,req)&&req.nonce==42&&req.id==18&&req.saved==previewSaved&&req.draftOffsets==xyz);
    assert(!ParseFbtPreviewRequest(payload+" extra",req)&&req.nonce==42);
    assert(!ParseFbtPreviewRequest(" "+payload,req)&&req.id==18);
    assert(!ParseFbtPreviewRequest("-"+payload,req)&&req.nonce==42);

    assert(CompareFbtFrozen(freeze,freeze.frozenAt,freeze.frozenAt,previewSaved,zero,draft,zero,diffs));
    for(auto d:diffs)assert(d.mm==0&&d.angleTenths==0);
    draft.fill(1);
    assert(CompareFbtFrozen(freeze,freeze.frozenAt+1,freeze.frozenAt,previewSaved,zero,draft,zero,diffs));
    for(auto d:diffs)assert(d.angleTenths==900&&d.mm<=9);
    xyz[0]={10,0,0};
    assert(CompareFbtFrozen(freeze,freeze.frozenAt+1,freeze.frozenAt,previewSaved,zero,previewSaved,xyz,diffs)&&diffs[0].mm==100&&diffs[0].angleTenths==0);
    auto mirrored=freeze;mirrored.snapshot.mirror=true;
    assert(CompareFbtFrozen(mirrored,mirrored.frozenAt,mirrored.frozenAt,previewSaved,zero,previewSaved,xyz,diffs)&&diffs[0].mm==100);
    auto qflip=freeze;qflip.snapshot.proximalOrientation[0]={-1,0,0,0};
    assert(CompareFbtFrozen(qflip,qflip.frozenAt,qflip.frozenAt,previewSaved,zero,draft,zero,diffs)&&diffs[0].angleTenths==0);
    assert(!CompareFbtFrozen(freeze,freeze.frozenAt-1,freeze.frozenAt,previewSaved,zero,draft,xyz,diffs));
    assert(!CompareFbtFrozen(freeze,freeze.frozenAt+1,freeze.frozenAt-1,previewSaved,zero,draft,xyz,diffs));
    assert(!CompareFbtFrozen(freeze,freeze.frozenAt+kFbtFreezeHoldMs,freeze.frozenAt,previewSaved,zero,draft,xyz,diffs));
    xyz[7]={20,20,20};
    assert(!CompareFbtFrozen(freeze,freeze.frozenAt+1,freeze.frozenAt,previewSaved,zero,draft,xyz,diffs));
    // V2 protocol binds the comparison to the exact selected route and
    // immutable freeze, even if another provider/slot has the same frozenAt.
    KinectActiveRoute previewRoute{};previewRoute.slot=2;previewRoute.epoch.fill('b');
    auto scopedFreeze=freeze;scopedFreeze.route=previewRoute;scopedFreeze.generation=7;
    const auto scopedPayload=std::string(32,'b')+" 2 42 "+std::to_string(scopedFreeze.frozenAt)+" "+FormatFbtProfile(previewSaved)+" "+FormatFbtOffsets(zero)+" "+FormatFbtProfile(draft)+" "+FormatFbtOffsets(zero);
    FbtPreviewRequestV2 scopedReq{};
    assert(ParseFbtPreviewRequestV2(scopedPayload,scopedReq)&&scopedReq.route==previewRoute&&scopedReq.preview.nonce==42);
    assert(!ParseFbtPreviewRequestV2("0"+scopedPayload,scopedReq));
    auto bad=scopedPayload;bad[33]='0';assert(!ParseFbtPreviewRequestV2(bad,scopedReq));
    bad=scopedPayload;bad.insert(35,"0");assert(!ParseFbtPreviewRequestV2(bad,scopedReq));
    assert(CompareFbtFrozenV2(scopedFreeze,previewRoute,scopedFreeze.frozenAt+1,scopedReq,diffs));
    auto otherRoute=previewRoute;otherRoute.epoch.fill('c');
    assert(!CompareFbtFrozenV2(scopedFreeze,otherRoute,scopedFreeze.frozenAt+1,scopedReq,diffs));
    otherRoute=previewRoute;otherRoute.slot=1;
    assert(!CompareFbtFrozenV2(scopedFreeze,otherRoute,scopedFreeze.frozenAt+1,scopedReq,diffs));
    auto replaced=scopedFreeze;replaced.route=otherRoute;
    assert(!CompareFbtFrozenV2(replaced,previewRoute,scopedFreeze.frozenAt+1,scopedReq,diffs));
    assert(!CompareFbtFrozenV2(scopedFreeze,previewRoute,scopedFreeze.frozenAt+kFbtFreezeHoldMs,scopedReq,diffs));
    assert(scopedFreeze.renewedAt==scopedFreeze.frozenAt);
    assert(freeze.renewedAt==freeze.frozenAt&&freeze.status==FbtFreezeStatus::Frozen);

    const uint64_t expire=freeze.frozenAt+kFbtFreezeHoldMs;
    assert(freeze.Renew(expire-100));freeze.Tick(expire+100);
    assert(freeze.status==FbtFreezeStatus::Frozen&&freeze.LeftMs(expire+100)==kFbtFreezeHoldMs-200);
    freeze.Tick(expire-100+kFbtFreezeHoldMs);
    assert(freeze.status==FbtFreezeStatus::Expired&&!freeze.Resolve(0,heldProfile,heldOffsets,held)&&!freeze.Renew(expire+kFbtFreezeHoldMs));
    freeze.Release();assert(freeze.status==FbtFreezeStatus::Idle&&!freeze.Busy());
    frame.desktopValid=true; frame.desktop[0]={{0,1.7f,0},{.8,0,.6,0}};
    frame.desktop[1]={{-.65f,1.4f,0},{1,0,0,0}}; frame.desktop[2]={{.65f,1.4f,0},{1,0,0,0}};
    freeze.Begin(200000);
    for(int i=0;i<24;i++)freeze.Observe(200000+i*33,true,frame);
    assert(freeze.DesktopAvailable()&&!freeze.desktopLocked&&!freeze.ResolveDesktop(0,held));
    assert(freeze.LockDesktop(201000)&&freeze.ResolveDesktop(0,held)&&close(held.position.y,1.7f)&&held.orientation.y==.6);
    assert(freeze.ResolveDesktop(1,held)&&close(held.position.x,-.65f));
    assert(freeze.ResolveDesktop(2,held)&&close(held.position.x,.65f)&&!freeze.ResolveDesktop(3,held));
    freeze.Tick(201000+kFbtFreezeHoldMs);assert(!freeze.desktopLocked&&!freeze.ResolveDesktop(0,held));
    freeze.Begin(600000);frame.desktopValid=false;
    for(int i=0;i<24;i++)freeze.Observe(600000+i*33,true,frame);
    assert(freeze.status==FbtFreezeStatus::Frozen&&!freeze.DesktopAvailable()&&!freeze.LockDesktop(601000));
    freeze.Release();
    freeze.Begin(700000,true); frame.desktopValid=false;
    for(int i=0;i<30;i++) assert(!freeze.Observe(700000+i*33,true,frame));
    assert(freeze.status==FbtFreezeStatus::Capturing && freeze.count==30 && freeze.desktopCount==0);
    frame.desktopValid=true;
    for(int i=30;i<35;i++) assert(!freeze.Observe(700000+i*33,true,frame));
    assert(freeze.Observe(700000+35*33,true,frame)&&freeze.DesktopAvailable());
    freeze.Begin(800000,true); for(int i=0;i<5;i++) assert(!freeze.Observe(800000+i*33,true,frame));
    assert(freeze.Observe(800000+5*33,true,frame)&&freeze.DesktopAvailable());
    freeze.Release();
    freeze.Begin(1000); freeze.Tick(1000+kFbtFreezeCaptureMs);assert(freeze.status==FbtFreezeStatus::Timeout);
    auto badFrame=frame;badFrame.legacyOrientation[5].w=std::numeric_limits<double>::quiet_NaN();
    freeze.Begin(2000);for(int i=0;i<24;i++)assert(!freeze.Observe(2000+i*33,true,badFrame));
    assert(freeze.count==0&&freeze.status==FbtFreezeStatus::Capturing);
}
