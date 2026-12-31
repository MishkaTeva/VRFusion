#include "../driver_vrfusion/src/fbt_submission.h"
#include <cassert>
#include <iostream>
using namespace vrfusion;
int main(){
    assert(FbtSubmissionCode(false,true,true,{true,true})=='D');
    assert(FbtSubmissionCode(true,false,true,{true,true})=='I');
    assert(FbtSubmissionCode(true,true,true,{true,true})=='F');
    assert(FbtSubmissionCode(true,true,true,{false,true})=='H');
    assert(FbtSubmissionCode(true,true,true,{})=='V');
    assert(FbtSubmissionCode(true,true,false,{})=='L');
    FbtSubmissionWindow w;std::array<char,8> states{'V','I','F','H','D','L','-','V'};
    assert(!w.Read(1000));assert(w.Commit(1000,1003,states));
    auto r=w.Read(1010);assert(r&&r->ageMs==10&&r->spanMs==3&&r->states==states);
    assert(FormatFbtSubmission(*r)=="1,10,3,VIFHDL-V");
    assert(!w.Read(1002)&&w.Read(1249)&&!w.Read(1250));
    assert(!w.Commit(1005,1105,states)&&!w.Read(1105));
    assert(w.Commit(2000,2000,states));assert(w.Commit(2000,2001,states)); // same system tick, new completed batch
    assert(!w.Commit(1999,2001,states)&&!w.Read(2002));
    assert(!w.Commit(0,0,states)&&!w.Commit(2002,2001,states));
    states[0]='?';assert(!w.Commit(3000,3001,states));states[0]='-';
    assert(w.Commit(UINT64_MAX-100,UINT64_MAX-1,states));assert(w.Read(UINT64_MAX));
    w.Reset();assert(!w.Read(UINT64_MAX));states.fill('-');assert(w.Commit(5000,5000,states));assert(w.Read(5000)->states==states);
    std::cout<<"FBT_SUBMISSION_PASS\n";
}
