// F2 explicit-input model fit. No device, calibration, persistence or network.
#include "neck_offset_fit.h"
#include <array>
#include <charconv>
#include <cmath>
#include <cstdint>
#include <iomanip>
#include <iostream>
#include <locale>
#include <sstream>
#include <string>
#include <string_view>
#include <vector>
#ifdef _WIN32
#include <cstdio>
#include <fcntl.h>
#include <io.h>
#endif

namespace {
namespace n=vrfusion_diag::neck_fit;
constexpr std::string_view kHeader="VRFUSION_NECK_FIT_V1";
constexpr std::string_view kConsent="--independent-marker-model";
constexpr std::size_t kMaxLine=512, kMaxToken=48;
constexpr std::size_t kMaxTotal=(n::kMaxSamples+1)*(kMaxLine+2);
constexpr double kUnitTolerance=0.001; // absolute squared-norm error

enum class Read { Line, End, Invalid };

// Read one bounded line at a time; a final unterminated record is ambiguous,
// not a complete observation. Accept LF or CRLF only, printable ASCII payload.
Read readLine(std::istream& input,std::string& line,std::size_t& total){
    line.clear();
    for(;;){
        const int c=input.get();
        if(c==std::char_traits<char>::eof())
            return input.eof()&&!input.bad()&&line.empty()?Read::End:Read::Invalid;
        if(++total>kMaxTotal)return Read::Invalid;
        if(c=='\n'){
            if(!line.empty()&&line.back()=='\r')line.pop_back();
            return Read::Line;
        }
        if(line.size()>=kMaxLine||(!line.empty()&&line.back()=='\r')
                ||(c!='\r'&&(c<0x20||c>0x7e)))return Read::Invalid;
        line.push_back(static_cast<char>(c));
    }
}

// Exactly 12 nonempty, length-bounded tokens separated by one ASCII space.
bool split(std::string_view line,std::array<std::string_view,12>& fields){
    std::size_t start=0;
    for(std::size_t i=0;i<fields.size();++i){
        std::size_t end=line.find(' ',start);
        if(i+1==fields.size()){
            if(end!=std::string_view::npos)return false;
            end=line.size();
        }else if(end==std::string_view::npos)return false;
        if(end<=start||end-start>kMaxToken)return false;
        fields[i]=line.substr(start,end-start);
        start=end+1;
    }
    return true;
}
bool digit(char c){return c>='0'&&c<='9';}
bool positiveInteger(std::string_view token,uint64_t& value){
    if(token.empty()||token.size()>20||token.front()<'1'||token.front()>'9')return false;
    for(char c:token)if(!digit(c))return false;
    const auto parsed=std::from_chars(token.data(),token.data()+token.size(),value);
    return parsed.ec==std::errc{}&&parsed.ptr==token.data()+token.size()&&value>0;
}

// Explicit decimal/exponent grammar, locale-independent conversion; no
// NaN/Inf, hex, suffixes, comma decimal, partial parse or nonzero underflow.
bool finiteDecimal(std::string_view token,double& value){
    if(token.empty())return false;
    std::size_t i=0,digits=0;
    bool nonzero=false;
    if(token[i]=='+'||token[i]=='-')++i;
    while(i<token.size()&&digit(token[i])){nonzero|=token[i]!='0';++digits;++i;}
    if(i<token.size()&&token[i]=='.'){
        ++i;
        while(i<token.size()&&digit(token[i])){nonzero|=token[i]!='0';++digits;++i;}
    }
    if(!digits)return false;
    if(i<token.size()&&(token[i]=='e'||token[i]=='E')){
        ++i;
        if(i<token.size()&&(token[i]=='+'||token[i]=='-'))++i;
        const auto start=i;
        while(i<token.size()&&digit(token[i]))++i;
        if(i==start)return false;
    }
    if(i!=token.size())return false;
    std::istringstream parser{std::string(token)};
    parser.imbue(std::locale::classic());
    parser>>std::noskipws>>value;
    return !parser.fail()&&parser.eof()&&std::isfinite(value)&&(!nonzero||value!=0.);
}

bool readSamples(std::istream& input,std::vector<n::Sample>& samples){
    std::string line;line.reserve(kMaxLine);
    std::size_t total=0;
    if(readLine(input,line,total)!=Read::Line||line!=kHeader)return false;
    uint64_t expectedEpoch=0,lastMicros=0;
    for(;;){
        const auto read=readLine(input,line,total);
        if(read==Read::End)return samples.size()>=n::kMinSamples;
        if(read!=Read::Line||samples.size()>=n::kMaxSamples)return false;
        std::array<std::string_view,12> fields{};
        if(!split(line,fields))return false;
        uint64_t epoch=0,micros=0;
        if(!positiveInteger(fields[0],epoch)||!positiveInteger(fields[1],micros)
                ||(expectedEpoch&&epoch!=expectedEpoch)||micros<=lastMicros)return false;
        std::array<double,10> value{};
        for(std::size_t i=0;i<value.size();++i)
            if(!finiteDecimal(fields[i+2],value[i]))return false;
        for(std::size_t i=0;i<6;++i)
            if(std::abs(value[i])>n::kMaxCoordinateMetres)return false;
        const auto w=value[6],x=value[7],y=value[8],z=value[9];
        const double norm=w*w+x*x+y*y+z*z;
        if(!std::isfinite(norm)||std::abs(norm-1.)>kUnitTolerance)return false;
        const auto q=n::Quat::FromComponents(w,x,y,z);
        if(!q)return false;
        samples.push_back({{value[0],value[1],value[2]},
                           {value[3],value[4],value[5]},*q,{epoch,micros}});
        expectedEpoch=epoch;lastMicros=micros;
    }
}

const char* status(n::Status state){
    switch(state){
    case n::Status::Accepted:return "ACCEPTED";
    case n::Status::InvalidInput:return "INVALID_INPUT";
    case n::Status::InsufficientExcitation:return "INSUFFICIENT_EXCITATION";
    case n::Status::MovingTorso:return "MOVING_TORSO";
    case n::Status::OutOfRange:return "OUT_OF_RANGE";
    case n::Status::ResidualTooHigh:return "RESIDUAL_TOO_HIGH";
    case n::Status::Ambiguous:return "AMBIGUOUS";
    }
    return "INVALID_INPUT";
}
void report(const char* state,const n::Candidate* candidate=nullptr){
    std::cout.imbue(std::locale::classic());
    std::cout<<"{\"scope\":\"explicit_independent_marker_model\",\"status\":\""<<state
             <<"\",\"provenance_verified\":false,\"calibration_applied\":false";
    if(candidate){
        // No absolute coordinates/pivot or raw measurements in the report.
        std::cout<<std::fixed<<std::setprecision(10)
                 <<",\"neck_offset_m\":"<<candidate->neckOffsetMetres
                 <<",\"neck_offset_cm\":"<<candidate->neckOffsetMetres*100.
                 <<",\"rms_residual_m\":"<<candidate->rmsResidualMetres
                 <<",\"max_residual_m\":"<<candidate->maxResidualMetres
                 <<",\"predictor_rms\":"<<candidate->predictorRms
                 <<",\"torso_span_m\":"<<candidate->torsoSpanMetres;
    }
    std::cout<<"}\n";
}
void help(){
    std::cout<<"F2 local advisory model fit; no device, file search, calibration or save.\n"
             <<"Usage: neck_offset_cli --independent-marker-model < explicit-input.txt\n"
             <<"This flag acknowledges independently measured eye/torso markers, not\n"
             <<"VRFusion-generated eye position (circular), and a stationary pivot model.\n"
             <<"Provenance and physical accuracy are not verified. Do not apply automatically.\n"
             <<"stdin: exact first line VRFUSION_NECK_FIT_V1, then 8..256 terminated rows:\n"
             <<"epoch time_us eye_x eye_y eye_z torso_x torso_y torso_z qw qx qy qz\n"
             <<"Positive one epoch, strictly increasing positive microseconds; positions\n"
             <<"in metres, both markers in the same OpenVR world frame. Quaternion wxyz\n"
             <<"maps HMD local to OpenVR world, squared norm within 0.001 of 1.\n"
             <<"One ASCII space between fields; LF/CRLF and EOF after final line.\n"
             <<"Use independently observed near-stationary torso and varied nod/turn.\n"
             <<"Exit 0: accepted model candidate, 1: fit refused, 2: invalid input/usage.\n";
}
}

int main(int argc,char** argv){
    try{
        if(argc==2&&std::string_view(argv[1])=="--help"){help();return 0;}
        if(argc!=2||std::string_view(argv[1])!=kConsent){report("INVALID_USAGE");return 2;}
#ifdef _WIN32
        // Text input mode can treat Ctrl-Z as EOF and hide trailing bytes.
        // Set only this process's stdin stream to binary for exact framing.
        if(_setmode(_fileno(stdin),_O_BINARY)==-1){report("INVALID_INPUT");return 2;}
#endif
        std::vector<n::Sample> samples;samples.reserve(n::kMaxSamples);
        if(!readSamples(std::cin,samples)){report("INVALID_INPUT");return 2;}
        const auto result=n::Fit(samples.data(),samples.size());
        if(result.status==n::Status::Accepted&&result.candidate){
            report(status(result.status),&*result.candidate);return 0;
        }
        if(result.status==n::Status::Accepted){report("INVALID_INPUT");return 2;}
        report(status(result.status));
        return result.status==n::Status::InvalidInput?2:1;
    }catch(...){report("INVALID_INPUT");return 2;}
}
