#include "h2_wire.h"
#include <fstream>
#include <iostream>
#include <string>
using namespace vrfusion_native::h2;
using namespace vrfusion_native::h2::wire;

namespace {
struct Binding final:VerifiedBinding{
    Scope scope;
    explicit Binding(Scope s):scope(s){}
    bool Current(const Scope& s,int64_t decoder)const noexcept override{return s.Matches(scope)&&(decoder==0||decoder==5);}
};
}

int main(int argc,char** argv){
    const std::string challenge="0123456789abcdef0123456789abcdef";
    Scope s{7,9,(std::numeric_limits<int64_t>::min)()+1,11,2,1440,720,90000};
    std::ifstream input(argc==2?argv[1]:"tests/fixtures/h2_wire.tsv");
    std::string line,good;
    if(!std::getline(input,line))return 2;
    if(!line.empty()&&line.back()=='\r')line.pop_back();
    if(line!="valid\tline")return 2;
    unsigned rows=0,accepted=0;std::array<Record,6> validRecords{};
    while(std::getline(input,line)){
        if(!line.empty()&&line.back()=='\r')line.pop_back();
        ++rows;
        if(line.size()<3||line[1]!='\t'||(line[0]!='0'&&line[0]!='1'))return 2;
        const bool expected=line[0]=='1';line.erase(0,2);line+='\n';
        auto r=Parse(line,challenge,s);
        if(r.has_value()!=expected){std::cerr<<"row "<<rows<<'\n';return 1;}
        if(r){
            if(accepted>=validRecords.size())return 2;
            validRecords[accepted++]=*r;
            if(Encode(*r,challenge)!=line)return 1;
            if(good.empty())good=line;
        }
    }
    if(!input.eof()||rows!=25||accepted!=6)return 2;
    auto replace=[&](std::string target,std::string replacement){auto a=good;a.replace(a.find(target),target.size(),replacement);return a;};
    for(const auto& bad:{good.substr(0,good.size()-1),good+good,replace("\n","\r\n"),
        replace("OFFER ","OFFER  "),replace(" 7 ","\t7 "),replace(" 7 "," \xef\xbc\x97 "),good+"x"}){
        if(Parse(bad,challenge,s))return 1;
    }
    if(Parse(good,challenge,Scope{})||Parse(good,"0123456789ABCDEF0123456789ABCDEF",s))return 1;
    Record forged{Kind::Offer,s,5,0,{}};if(!Encode(forged,challenge).empty())return 1;
    auto owner=std::make_shared<Binding>(s);DecoderAck machine;
    const auto& offer=validRecords[0];const auto& configured=validRecords[1];const auto& visible=validRecords[2];
    if(!machine.Arm(s,owner,10)||!machine.Accept(Event::Offer,owner.get(),offer.scope,11,offer.decoder)
        ||!machine.Accept(Event::Configured,owner.get(),configured.scope,12,configured.decoder)
        ||machine.Accept(Event::Visible,owner.get(),visible.scope,13,visible.decoder,visible.ordinal,false,*visible.output)
        ||!machine.Accept(Event::AccessUnit,owner.get(),s,14,5,1,true)
        ||!machine.Accept(Event::Visible,owner.get(),visible.scope,15,visible.decoder,visible.ordinal,false,*visible.output)
        ||!machine.Accept(Event::Check,owner.get(),s,16,5,1)||machine.Accept(Event::Check,owner.get(),s,17,5,1))return 1;
    const auto& revoke=validRecords[5];
    if(machine.Accept(Event::Revoke,owner.get(),revoke.scope,18,revoke.decoder)||machine.State()!=Phase::Retired)return 1;
    std::cout<<"H2_WIRE_CPP_PASS "<<rows<<" cases\n";
}
