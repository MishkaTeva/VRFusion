// Run from the repository root with tests/fixtures/h2_decoder_ack.tsv.
#include "h2_decoder_ack.h"
#include <fstream>
#include <iostream>
#include <map>
#include <set>
#include <sstream>
#include <string>

using namespace vrfusion_native::h2;
namespace {
struct FakeBinding final : VerifiedBinding {
    bool live=true;
    bool Current(const Scope&,int64_t decoder) const noexcept override {
        return live && (decoder==0 || decoder==5);
    }
};
const std::map<std::string,Event> events{
    {"OFFER",Event::Offer},{"CONFIGURED",Event::Configured},{"AU",Event::AccessUnit},
    {"VISIBLE",Event::Visible},{"REVOKE",Event::Revoke},{"CHECK",Event::Check}
};
const std::map<Phase,std::string> phases{
    {Phase::Off,"OFF"},{Phase::Armed,"ARMED"},{Phase::Offered,"OFFERED"},
    {Phase::Configured,"CONFIGURED"},{Phase::Visible,"VISIBLE"},{Phase::Retired,"RETIRED"}
};
}
int main(int argc,char** argv){
    std::ifstream file(argc==2?argv[1]:"tests/fixtures/h2_decoder_ack.tsv");
    std::string line,previous;
    if(!std::getline(file,line) || line.find("scenario\tevent\tms\t")!=0)return 2;
    std::set<std::string> cases;
    std::unique_ptr<DecoderAck> machine;
    std::shared_ptr<FakeBinding> a,b;
    unsigned rows=0;
    while(std::getline(file,line)){
        ++rows;
        std::istringstream row(line);
        std::string name,event,binding,phase,extra;
        int64_t now,decoder,ordinal;
        int idr,expected;
        Scope s;
        Output out;
        if(!(row>>name>>event>>now>>binding>>s.attempt>>s.revision>>s.generation>>s.epoch
                >>s.codec>>s.width>>s.height>>s.fpsMilli>>decoder>>ordinal>>idr
                >>out.width>>out.height>>out.cropMask>>out.left>>out.top>>out.right>>out.bottom
                >>expected>>phase) || (row>>extra))return 2;
        if(name!=previous){
            if(!cases.insert(name).second)return 2;
            previous=name;
            machine=std::make_unique<DecoderAck>();
            a=std::make_shared<FakeBinding>();
            b=std::make_shared<FakeBinding>();
        }
        if(binding!="A" && binding!="B" && binding!="NONE" && binding!="LOST")return 2;
        a->live=binding!="LOST"; // includes an attempted ABA after retirement
        const auto owner=binding=="NONE"?nullptr:(binding=="B"?b:a);
        const bool ok=event=="ARM"?machine->Arm(s,owner,now):
            machine->Accept(events.at(event),owner.get(),s,now,decoder,ordinal,idr==1,out);
        if(static_cast<int>(ok)!=expected || phases.at(machine->State())!=phase){
            std::cerr<<name<<" "<<event<<" failed at line "<<rows+1<<'\n';
            return 1;
        }
    }
    if(!file.eof() || cases.size()!=61 || rows!=356)return 2;
    std::cout<<"H2 C++ PASS "<<cases.size()<<" cases, "<<rows<<" transitions\n";
}
