#include "../driver_vrfusion/src/gamepad_input_owner.h"
#include "../driver_vrfusion/src/input_publish_retry.h"
#include <cstdlib>
#include <iostream>
#include <random>
using namespace vrfusion;
#define CHECK(v) do {if(!(v)){std::cerr<<"failed: "<<#v<<" line "<<__LINE__<<'\n';std::exit(1);}} while(false)

struct Map {
    uint64_t version=1;
    float deadzone=.08f,sensitivity=1.f;
    int axes[4]{0,1,2,3},invert[4]{1,1,1,1};
    int buttons[16]{8,9,3,4,2,7,10,5,11,12,0,0,0,0,1,6};
};
struct Fixture {
    Map map;
    GamepadInputOwner owner;
    PhysicalPadInput phys;
    bool optIn=true,connected=true;
    Fixture(){map.buttons[6]=map.buttons[7]=0;}
    GamepadInputOwner::Decision Step(uint64_t ms,bool transition=false,bool epoch=false,bool both=true){
        auto d=owner.Begin(connected,transition,epoch,optIn,ms,phys,map);
        // Same driver branch: both hands receive same mapped source or a
        // disconnected neutral sample, never one hand's held input only.
        const PhysicalPadInput output=d.publishGame?phys:PhysicalPadInput{};
        if(!d.publishGame) {
            CHECK(MapPadInput(output,map,true).Neutral()&&MapPadInput(output,map,false).Neutral());
            const bool visible=owner.CompleteNeutral(d.mappedNeutral,both);
            CHECK(visible==(d.menuRequested&&both));
            CHECK(!owner.CompleteNeutral(false,true));
        }
        CHECK(!d.menuRequested||!d.publishGame);
        return d;
    }
    void Arm(){CHECK(!Step(100).publishGame);CHECK(!Step(110).publishGame);CHECK(Step(120).publishGame);}
    void Chord(bool pressed){phys.buttons[6]=phys.buttons[7]=pressed?1.f:0.f;}
    void Open(){Chord(true);CHECK(!Step(200).menuRequested);CHECK(!Step(500).menuRequested);CHECK(Step(800).menuRequested);}
};

int main(){
    // Differential oracle uses the exact previous production branch and
    // real MapPadInput/G2 gate. No synthetic alternate deadzone.
    std::mt19937 rng(3921);
    GamepadInputOwner next;
    PadRouteInputGate old;
    Map mapping;
    for(uint64_t i=0;i<20000;++i){
        PhysicalPadInput p{};
        const bool connected=(rng()%13)!=0, loss=(rng()%23)==0, epoch=(rng()%19)==0;
        const bool both=(rng()%5)!=0;
        mapping.version=i;
        for(auto& action:mapping.buttons) action=static_cast<int>(rng()%13);
        for(auto& axis:mapping.axes)axis=static_cast<int>(rng()%7)-1;
        for(auto& inverse:mapping.invert)inverse=(rng()%2)?1:-1;
        mapping.deadzone=static_cast<float>(rng()%41)/100.f;
        mapping.sensitivity=.3f+static_cast<float>(rng()%171)/100.f;
        if(rng()%3) {
            p.buttons[rng()%16]=static_cast<float>(1+rng()%255)/255.f;
            p.axes[rng()%6]=static_cast<float>(static_cast<int>(rng()%65536)-32768)/32767.f;
        }
        const bool oldGame=old.Begin(connected,loss,epoch);
        const auto d=next.Begin(connected,loss,epoch,false,i,p,mapping);
        CHECK(oldGame==d.publishGame&&!d.menuRequested&&!d.optInAccepted);
        if(!oldGame){
            const bool neutral=MapPadInput(p,mapping,true).Neutral()&&MapPadInput(p,mapping,false).Neutral();
            CHECK(d.mappedNeutral==neutral);
            old.CompleteNeutral(neutral,both);
            next.CompleteNeutral(d.mappedNeutral,both);
        }
        CHECK(old.Waiting()==next.Waiting());
    }
    // A mapped system action on Back/Start refuses the feature.
    {
        Fixture f;f.map.buttons[6]=10;f.Chord(true);
        const auto d=f.Step(100);CHECK(d.publishGame&&!d.optInAccepted&&!d.menuRequested);
    }
    // Enable while held must not audition a menu or publish held actions.
    {
        Fixture f;f.Chord(true);f.phys.buttons[0]=1;
        for(uint64_t t:{100ULL,400ULL,700ULL,1000ULL})CHECK(!f.Step(t).publishGame&&f.owner.Waiting());
        f.Chord(false);f.phys.buttons[0]=0;
        CHECK(!f.Step(1010,false,false,false).publishGame);
        CHECK(f.owner.Waiting());
        CHECK(!f.Step(1020).publishGame);CHECK(f.Step(1030).publishGame);
    }
    // A canceled partial chord cannot leak a held trigger, stick or action
    // even when raw button threshold would say neutral.
    {
        Fixture f;f.Arm();f.Chord(true);CHECK(!f.Step(200).publishGame);
        f.phys.buttons[7]=0;f.phys.buttons[14]=1.f/255.f;
        CHECK(!f.Step(300).publishGame);
        f.Chord(false);CHECK(!f.Step(400).publishGame);
        f.phys.buttons[14]=0;f.phys.axes[2]=.081f;
        CHECK(!f.Step(410).publishGame);
        f.phys.axes[2]=0;CHECK(!f.Step(420,false,false,false).publishGame);
        CHECK(f.owner.Waiting());
        CHECK(!f.Step(430).publishGame);CHECK(!f.owner.Waiting());CHECK(f.Step(440).publishGame);
    }
    // Menu open and exit still require actual dual neutral publish after
    // full release, never one hand or a failed retry.
    {
        Fixture f;f.Arm();f.Open();f.Chord(false);f.phys.buttons[0]=1;
        CHECK(f.Step(850).menuRequested);
        f.Chord(true);CHECK(f.Step(900).menuRequested);CHECK(f.Step(1200).menuRequested);
        CHECK(!f.Step(1500).menuRequested);f.Chord(false);
        CHECK(!f.Step(1510).publishGame);
        f.phys.buttons[0]=0;
        CHECK(!f.Step(1520,false,false,false).publishGame);
        CHECK(!f.Step(1530).publishGame);CHECK(f.Step(1540).publishGame);
    }
    // Disconnect, same-slot epoch transition, map changes, and disabling
    // retire the menu and prevent a held old action from reappearing.
    for(int reason=0;reason<4;++reason){
        Fixture f;f.Arm();f.Open();f.phys.buttons[0]=1;
        if(reason==0)f.connected=false;
        if(reason==2)++f.map.version;
        if(reason==3)f.optIn=false;
        auto d=f.Step(810,reason==1,reason==1);
        CHECK(!d.publishGame&&!d.menuRequested);
        f.connected=true;CHECK(!f.Step(820).publishGame);
        f.Chord(false);f.phys.buttons[0]=0;CHECK(!f.Step(830).publishGame);
        CHECK(f.Step(840).publishGame);
    }
    // Leaving menu ownership must require physical chord release, even
    // while disabled and Back/Start are (temporarily) unmapped.
    for(int interruption=0;interruption<3;++interruption) {
        Fixture f;f.Arm();f.Chord(true);CHECK(!f.Step(200).publishGame);
        f.optIn=false;CHECK(!f.Step(210).publishGame);
        CHECK(!f.Step(220).publishGame&&f.owner.Waiting());
        f.map.buttons[6]=1;++f.map.version;
        CHECK(!f.Step(230).publishGame);
        if(interruption==0){f.connected=false;CHECK(!f.Step(240).publishGame);f.connected=true;}
        if(interruption==1){CHECK(!f.Step(229).publishGame);}
        if(interruption==2){CHECK(!f.Step(240).publishGame);}
        CHECK(!f.Step(250,false,interruption==0).publishGame);
        f.Chord(false);
        CHECK(!f.Step(260,false,false,false).publishGame&&f.owner.Waiting());
        CHECK(!f.Step(261).publishGame&&!f.owner.Waiting());CHECK(f.Step(262).publishGame);
        f.phys.buttons[6]=1;CHECK(f.Step(270).publishGame);
    }
    // A clock discontinuity before the first release cannot arm the menu.
    {
        Fixture f;CHECK(!f.Step(100).publishGame);
        CHECK(!f.Step(99).publishGame&&f.owner.Waiting());
        CHECK(!f.Step(100).publishGame&&!f.owner.Waiting());
        CHECK(f.Step(101).publishGame);
    }
    // Backward/gapped clock closes the menu; no held action slips through.
    for(uint64_t time:{799ULL,1400ULL}){
        Fixture f;f.Arm();f.Open();
        CHECK(!f.Step(time).menuRequested);CHECK(!f.Step(time+10).publishGame);
        f.Chord(false);CHECK(!f.Step(time+20).publishGame);CHECK(f.Step(time+30).publishGame);
    }
    // Candidate is never visible from a failed dual neutral publication.
    // It may not reopen while the physical chord is still held.
    {
        Fixture f;f.Arm();f.Chord(true);f.Step(200);f.Step(500);
        CHECK(f.Step(800,false,false,false).menuRequested);
        CHECK(!f.Step(810).menuRequested);CHECK(!f.Step(1000).menuRequested);
        f.Chord(false);CHECK(!f.Step(1010).publishGame);CHECK(f.Step(1020).publishGame);
        f.Chord(true);CHECK(!f.Step(1030).menuRequested);CHECK(!f.Step(1330).menuRequested);
        CHECK(f.Step(1630).menuRequested);
    }
    // After an open, releasing just one chord key cannot re-toggle.
    {
        Fixture f;f.Arm();f.Open();f.phys.buttons[7]=0;CHECK(f.Step(810).menuRequested);
        f.Chord(true);CHECK(f.Step(820).menuRequested);CHECK(f.Step(1120).menuRequested);
        CHECK(f.Step(1420).menuRequested);f.Chord(false);CHECK(f.Step(1430).menuRequested);
        f.Chord(true);CHECK(f.Step(1440).menuRequested);CHECK(f.Step(1740).menuRequested);
        CHECK(!f.Step(2040).menuRequested);
    }
    // Existing retry contract: first failure cannot acknowledge neutral,
    // a skip before the retry interval does not erase the failure.
    {
        Fixture f;f.Arm();f.Chord(true);
        InputPublishRetry left,right;
        CHECK(left.Decide(true,false,200)==InputPublishDecision::Full);
        left.Complete(true,200);right.Complete(false,200);
        CHECK(!f.Step(200,false,false,false).publishGame);
        f.Chord(false);
        CHECK(right.Decide(false,false,250)==InputPublishDecision::Skip);
        CHECK(!f.Step(250,false,false,false).publishGame&&f.owner.Waiting());
        CHECK(right.Decide(false,false,300)==InputPublishDecision::Full);
        right.Complete(true,300);
        CHECK(!f.Step(300).publishGame&&!f.owner.Waiting());
        CHECK(f.Step(301).publishGame);
    }
    std::cout<<"GAMEPAD_INPUT_OWNER_PASS (20000 differential frames)\n";
}
