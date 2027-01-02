#include "manual_input.h"
#include <cstdlib>
#include <cstring>
#include <iostream>
#include <locale>
#include <new>
#include <sstream>
#include <vector>

namespace allocation_probe {
thread_local bool enabled=false;
thread_local std::size_t calls=0;
}
void* operator new(std::size_t size){
    if(allocation_probe::enabled)++allocation_probe::calls;
    if(void* p=std::malloc(size?size:1))return p;
    throw std::bad_alloc();
}
void* operator new[](std::size_t size){return ::operator new(size);}
void operator delete(void* p)noexcept{std::free(p);}
void operator delete[](void* p)noexcept{::operator delete(p);}
void operator delete(void* p,std::size_t)noexcept{::operator delete(p);}
void operator delete[](void* p,std::size_t)noexcept{::operator delete[](p);}

#define CHECK(x) do {if(!(x)){std::cerr<<"CHECK failed line "<<__LINE__<<": " #x "\n";std::abort();}}while(false)
namespace {
using namespace vrfusion_diag::manual_input;
void framing(){
    for(const std::string eol:{std::string("\n"),std::string("\r\n")}){
        std::istringstream exact("abcd"+eol+"xy"+eol);
        std::string line;std::size_t total=0;
        const std::size_t budget=6+2*eol.size();
        CHECK(read_line(exact,line,total,4,budget)==Read::Line&&line=="abcd"&&total==4+eol.size());
        CHECK(read_line(exact,line,total,4,budget)==Read::Line&&line=="xy"&&total==budget);
        CHECK(read_line(exact,line,total,4,budget)==Read::End&&line.empty()&&total==budget);
        std::istringstream longRow("abcde"+eol);
        total=0;CHECK(read_line(longRow,line,total,4,50)==Read::Invalid&&total==5);
        std::istringstream insufficient("abcd"+eol);
        total=0;CHECK(read_line(insufficient,line,total,4,3+eol.size())==Read::Invalid);
        std::istringstream empty(eol);total=0;
        CHECK(read_line(empty,line,total,4,50)==Read::Line&&line.empty());
        std::istringstream nonempty(eol);total=0;
        CHECK(read_line(nonempty,line,total,4,50,false)==Read::Invalid);
    }
    for(const std::string invalid:{"a\rb\n","a\r\r\n","abcd","\r","a\r","a\tb\n","a\x7f\n","a\x80\n"}){
        std::istringstream stream(invalid);std::string line;std::size_t total=0;
        CHECK(read_line(stream,line,total,16,50)==Read::Invalid);
    }
    std::istringstream nul(std::string("a\0\n",3));std::string line;std::size_t total=0;
    CHECK(read_line(nul,line,total,16,50)==Read::Invalid);
    std::istringstream bad;bad.setstate(std::ios::badbit);total=0;
    CHECK(read_line(bad,line,total,16,50)==Read::Invalid);
    std::istringstream full("x");total=std::numeric_limits<std::size_t>::max();
    CHECK(read_line(full,line,total,16,total)==Read::Invalid&&total==std::numeric_limits<std::size_t>::max());
}
void tokens(){
    std::array<std::string_view,3> fields{};
    CHECK(split_exact("abc de f",fields,3)&&fields[0]=="abc"&&fields[1]=="de"&&fields[2]=="f");
    for(std::string_view input:{""," a b","a  b","a b c ","a b","a b c d","abcd b c","a b  c","a b "})
        CHECK(!split_exact(input,fields,3));
    uint64_t value=42;
    CHECK(unsigned_integer("0",value)&&value==0);
    CHECK(positive_integer("18446744073709551615",value)&&value==UINT64_MAX);
    for(std::string_view bad:{"","00","01","+1","-1","0x1","1x"," 1","1 ","18446744073709551616","111111111111111111111"}){
        value=42;CHECK(!unsigned_integer(bad,value)&&value==42);
    }
    value=42;CHECK(!positive_integer("0",value)&&value==42);
}
bool old_decimal(std::string_view token,double& value){
    // Prior explicit-stdin implementation, kept only as an independent
    // synthetic differential oracle. Fixed complete grammar then classic locale.
    if(token.empty()||token.size()>48)return false;
    std::size_t i=0,digits=0;bool nonzero=false;
    auto d=[](char c){return c>='0'&&c<='9';};
    if(token[i]=='+'||token[i]=='-')++i;
    while(i<token.size()&&d(token[i])){nonzero|=token[i]!='0';++digits;++i;}
    if(i<token.size()&&token[i]=='.'){
        ++i;while(i<token.size()&&d(token[i])){nonzero|=token[i]!='0';++digits;++i;}
    }
    if(!digits)return false;
    if(i<token.size()&&(token[i]=='e'||token[i]=='E')){
        ++i;if(i<token.size()&&(token[i]=='+'||token[i]=='-'))++i;
        const auto start=i;while(i<token.size()&&d(token[i]))++i;if(i==start)return false;
    }
    if(i!=token.size())return false;
    std::istringstream parser{std::string(token)};
    parser.imbue(std::locale::classic());parser>>std::noskipws>>value;
    return !parser.fail()&&parser.eof()&&std::isfinite(value)&&(!nonzero||value!=0.);
}
void numeric(){
    double value=9;
    CHECK(finite_decimal("+.5",value)&&value==.5);
    CHECK(finite_decimal("1.",value)&&value==1.);
    CHECK(finite_decimal("-0",value)&&value==0.&&std::signbit(value));
    CHECK(finite_decimal("0e-99999999999999999",value)&&value==0.);
    CHECK(finite_decimal("4.9406564584124654e-324",value)&&value==std::numeric_limits<double>::denorm_min());
    CHECK(finite_decimal("1.7976931348623157e308",value)&&value==std::numeric_limits<double>::max());
    for(std::string_view bad:{"","+","-",".","1e","1e+","1.2.3","1f","1,2","0x1p0","nan","NaN","inf","-Infinity"," 1","1 ","1e-500","1e309","2.4703282292062327e-324"}){
        value=9;CHECK(!finite_decimal(bad,value)&&value==9);
    }
    value=9;CHECK(!finite_decimal("1234",value,3)&&value==9);
    float f=1;
    CHECK(finite_float("-0",1.,f)&&f==0.f&&std::signbit(f));
    CHECK(finite_float("1e-45",1.,f)&&f==std::numeric_limits<float>::denorm_min());
    for(std::string_view bad:{"1e-50","1e40","2"}){f=7;CHECK(!finite_float(bad,1.,f)&&f==7);}
    f=7;CHECK(!finite_float("1e40",1e100,f)&&f==7);
    CHECK(!finite_float("1",std::numeric_limits<double>::quiet_NaN(),f)&&f==7);
    uint32_t rng=0x9e3779b9;const auto next=[&](){rng^=rng<<13;rng^=rng>>17;rng^=rng<<5;return rng;};
    std::vector<std::string> cases={".5","1.","+1.","-.5","-0","-0e999999999999999999999","0e-99999999999999999","4.9406564584124654e-324","2.4703282292062327e-324","1e-500","1e309","2.2250738585072014e-308","1.7976931348623157e308"};
    for(size_t i=0;i<20000;++i){
        const auto a=next()%1000000,b=next()%1000000;
        const int exp=static_cast<int>(next()%801)-400;
        cases.push_back((i%3==0?"-":i%3==1?"+":"")+std::to_string(a)+"."+std::to_string(b)+"e"+std::to_string(exp));
    }
    // Precompute independent reference results, measuring ordinary allocation
    // calls only during conversions, not the corpus, iostream setup or output.
    struct Result {bool ok;double value;};
    std::vector<Result> expected(cases.size());
    allocation_probe::calls=0;allocation_probe::enabled=true;
    for(size_t i=0;i<cases.size();++i)expected[i].ok=old_decimal(cases[i],expected[i].value);
    allocation_probe::enabled=false;const auto prior=allocation_probe::calls;
    allocation_probe::calls=0;allocation_probe::enabled=true;
    for(size_t i=0;i<cases.size();++i){
        double actual=0;
        const bool ok=finite_decimal(cases[i],actual);
        if(ok!=expected[i].ok||(ok&&std::memcmp(&actual,&expected[i].value,sizeof(double))!=0)){
            std::cerr<<"decimal oracle mismatch case "<<i<<"\n";std::abort();
        }
    }
    allocation_probe::enabled=false;const auto current=allocation_probe::calls;
    CHECK(current==0);
    std::cout<<"manual numeric differential "<<cases.size()<<" cases; ordinary allocations "<<prior<<" -> "<<current<<" PASS\n";
}
}
int main(){framing();tokens();numeric();std::cout<<"manual input framing/token/numeric PASS\n";}
