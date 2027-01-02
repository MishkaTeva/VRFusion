#include "h2_au_frame.h"
#include <cassert>
#include <fstream>
#include <iostream>
#include <sstream>
#include <vector>
using namespace vrfusion_native::h2::au;
static std::vector<uint8_t> hex(const std::string& s){
    std::vector<uint8_t> v;assert(s.size()%2==0);
    for(size_t i=0;i<s.size();i+=2)v.push_back(static_cast<uint8_t>(std::stoul(s.substr(i,2),nullptr,16)));
    return v;
}
int main(int argc,char** argv){
    std::ifstream f("tests/fixtures/h2_au_frame.tsv");std::string line;assert(std::getline(f,line));
    unsigned rows=0;
    while(std::getline(f,line)){
        std::istringstream input(line);int codec,startup,valid;std::string payload;assert(input>>codec>>startup>>valid>>payload);
        const auto v=hex(payload);assert(ValidPayload(codec,v.data(),v.size(),startup!=0)==(valid!=0));++rows;
    }
    assert(rows==21);
    auto key=hex("00000001674255000001684255000001658055"),p=hex("00000121805500000001214255");
    for(size_t chunk=1;chunk<=20;++chunk){
        Sender sender(1);std::vector<uint8_t> stream;int64_t last=0;
        auto admit=[&](int64_t ordinal,bool startup){assert(ordinal==last+1&&startup==(last==0));last=ordinal;return true;};
        auto write=[&](const uint8_t* data,size_t len){const size_t n=(std::min)(len,chunk);stream.insert(stream.end(),data,data+n);return static_cast<int>(n);};
        assert(sender.Send(key.data(),key.size(),admit,write));assert(sender.Send(p.data(),p.size(),admit,write));
        const auto h1=EncodeHeader(key.size(),1),h2=EncodeHeader(p.size(),2);
        assert(std::equal(h1.begin(),h1.end(),stream.begin()));assert(std::equal(key.begin(),key.end(),stream.begin()+HeaderBytes));
        assert(std::equal(h2.begin(),h2.end(),stream.begin()+HeaderBytes+key.size()));
        assert(stream.size()==2*HeaderBytes+key.size()+p.size()&&last==2&&!sender.Retired());
    }
    unsigned calls=0;Sender failed(1);auto admit=[](int64_t,bool){return true;};
    auto failure=[&](const uint8_t*,size_t)->int{return ++calls==1?4:0;};
    assert(!failed.Send(key.data(),key.size(),admit,failure)&&failed.Retired()&&calls==2);
    assert(!failed.Send(key.data(),key.size(),admit,failure)&&calls==2);
    Sender bad(1);assert(!bad.Send(p.data(),p.size(),admit,failure)&&bad.Retired()&&calls==2);
    assert(EncodeHeader(MaxPayload+1,1)==Header{}&&EncodeHeader(1,0)==Header{});
    assert(EncodeHeader(19,1)==(Header{'H','2','A','1',0,0,0,19,0,0,0,0,0,0,0,1}));
    // A validated but aged AU can be discarded only before admission. It
    // must not spend an ordinal or make a later ordinary picture a startup.
    for(int codec:{1,2}){
        const auto first=codec==1?key:hex("0000000140014255000001420142550000014401425500000126018055");
        const auto ordinary=codec==1?p:hex("0000010201805500000102014255");
        Sender sender(codec);unsigned decisions=0,written=0;int64_t last=0;
        auto drop=[&](int64_t ordinal,bool startup){assert(ordinal==last+1&&startup==(last==0));++decisions;return Admission::DropBeforeAdmission;};
        auto approve=[&](int64_t ordinal,bool startup){assert(ordinal==last+1&&startup==(last==0));++decisions;last=ordinal;return Admission::Accept;};
        auto emit=[&](const uint8_t*,size_t len){++written;return static_cast<int>((std::min)(len,size_t{3}));};
        assert(sender.TrySend(first.data(),first.size(),drop,emit)==SendOutcome::Dropped&&!sender.Retired()&&last==0&&written==0);
        assert(sender.TrySend(first.data(),first.size(),approve,emit)==SendOutcome::Sent&&last==1);
        const auto before=written;
        assert(sender.TrySend(ordinary.data(),ordinary.size(),drop,emit)==SendOutcome::Dropped&&!sender.Retired()&&written==before&&last==1);
        assert(sender.TrySend(first.data(),first.size(),approve,emit)==SendOutcome::Sent&&last==2&&decisions==4);
        // Dropping startup does not admit a non-IDR or bypass validation.
        Sender startup(codec);last=0;
        assert(startup.TrySend(first.data(),first.size(),drop,emit)==SendOutcome::Dropped);
        const auto beforeBad=decisions;
        assert(startup.TrySend(ordinary.data(),ordinary.size(),drop,emit)==SendOutcome::Retired&&startup.Retired()&&decisions==beforeBad);
        // Failure after the admission callback is terminal even before a
        // native byte is accepted. No second registration or ordinal retry.
        Sender late(codec);last=0;unsigned firstWrites=0;
        auto rejectFirst=[&](const uint8_t*,size_t)->int{++firstWrites;return -1;};
        assert(late.TrySend(first.data(),first.size(),approve,rejectFirst)==SendOutcome::Retired&&late.Retired()&&last==1&&firstWrites==1);
        const auto beforeRetry=decisions;
        assert(late.TrySend(first.data(),first.size(),drop,emit)==SendOutcome::Retired&&firstWrites==1&&decisions==beforeRetry);
    }
    // Test the actual sender against the existing admission gate. Startup
    // must stop at eight even if the transport is still accepting bytes.
    using namespace vrfusion_native::h2;
    struct Owner final:VerifiedBinding { bool Current(const Scope&,int64_t decoder)const noexcept override{return decoder==0||decoder==5;} };
    auto owner=std::make_shared<Owner>();Scope scope{1,2,-3,4,1,1440,720,90000};DecoderAck gate;
    assert(gate.Arm(scope,owner,10)&&gate.Accept(Event::Offer,owner.get(),scope,11)&&gate.Accept(Event::Configured,owner.get(),scope,12,5));
    Sender bound(1);std::vector<uint8_t> bytes;
    auto gated=[&](int64_t ordinal,bool startup){return gate.Accept(Event::AccessUnit,owner.get(),scope,13,5,ordinal,startup);};
    auto collect=[&](const uint8_t* data,size_t n){bytes.insert(bytes.end(),data,data+n);return static_cast<int>(n);};
    assert(bound.Send(key.data(),key.size(),gated,collect));assert(bound.Send(p.data(),p.size(),gated,collect));
    if(argc==2){std::ofstream output(argv[1],std::ios::binary);output.write(reinterpret_cast<const char*>(bytes.data()),static_cast<std::streamsize>(bytes.size()));assert(output.good());}
    for(int i=3;i<=8;++i)assert(bound.Send(p.data(),p.size(),gated,collect));
    const auto prior=bytes.size();assert(!bound.Send(p.data(),p.size(),gated,collect)&&bound.Retired()&&bytes.size()==prior);
    std::cout<<"H2_AU_CPP_PASS "<<rows<<" cases / 20 fragmentation widths\n";
}
