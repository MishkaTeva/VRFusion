// L1 explicit-input advisory only. No device, calibration, persistence or network.
#include "../../driver_vrfusion/src/fbt_twist_axis.h"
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
#ifdef _WIN32
#include <cstdio>
#include <fcntl.h>
#include <io.h>
#endif

namespace {
using vrfusion::FbtTwistAxisCalibrator;
using vrfusion::LimbVec3;
using vrfusion::TwistAxisReport;
using vrfusion::TwistAxisStatus;
constexpr std::string_view kHeader="VRFUSION_TWIST_AXIS_FIT_V1";
constexpr std::string_view kConsent="--independent-proximal-directions";
constexpr std::size_t kMaxLine=512, kMaxToken=48;
constexpr std::size_t kMaxTotal=(FbtTwistAxisCalibrator::kMaxHistory+2)*(kMaxLine+2);
// CLI framing guard: one local sweep, time stamps relative to its start.
// This is not a hardware timing or sample-rate assertion.
constexpr uint64_t kMaxRelativeMicros=30000000;
// Reject an orientation sign that cannot be chosen from the supplied hint.
// Dimensionless numerical ambiguity guard, NOT a measured physical tolerance.
constexpr double kSignAmbiguity=1e-6;

struct Sample { LimbVec3 upper; LimbVec3 lower; };
struct Input {
    LimbVec3 signHint;
    std::array<Sample,FbtTwistAxisCalibrator::kMaxHistory> samples{};
    unsigned count=0;
};
enum class Read { Line, End, Invalid };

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

template<std::size_t N>
bool split(std::string_view line,std::array<std::string_view,N>& fields){
    std::size_t start=0;
    for(std::size_t i=0;i<N;++i){
        std::size_t end=line.find(' ',start);
        if(i+1==N){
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

// Explicit finite decimal/exponent grammar; no NaN/Inf, hex, suffix,
// comma decimal, partial parse or nonzero underflow. Classic locale only.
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
bool limb(std::string_view token){
    return token=="left_knee"||token=="right_knee"||token=="left_elbow"||token=="right_elbow";
}
template<std::size_t N>
bool vec(const std::array<std::string_view,N>& fields,std::size_t start,LimbVec3& v){
    return start+2<N&&finiteDecimal(fields[start],v.x)&&finiteDecimal(fields[start+1],v.y)&&finiteDecimal(fields[start+2],v.z);
}

bool readInput(std::istream& stream,Input& input){
    std::string line;line.reserve(kMaxLine);std::size_t total=0;
    if(readLine(stream,line,total)!=Read::Line||line!=kHeader)return false;
    if(readLine(stream,line,total)!=Read::Line)return false;
    std::array<std::string_view,6> scope{};
    uint64_t expectedEpoch=0,lastMicros=0;
    if(!split(line,scope)||scope[0]!="SCOPE"||!positiveInteger(scope[1],expectedEpoch)
            ||!limb(scope[2])||!vec(scope,3,input.signHint))return false;
    // Copy only the known limb category before reusing the bounded line buffer.
    const std::string expectedLimb(scope[2]);
    for(;;){
        const auto read=readLine(stream,line,total);
        if(read==Read::End)return true;
        if(read!=Read::Line||input.count>=FbtTwistAxisCalibrator::kMaxHistory)return false;
        std::array<std::string_view,10> fields{};
        uint64_t epoch=0,micros=0;
        Sample sample{};
        if(!split(line,fields)||fields[0]!="SAMPLE"||!positiveInteger(fields[1],epoch)
                ||epoch!=expectedEpoch||fields[2]!=expectedLimb
                ||!positiveInteger(fields[3],micros)||micros<=lastMicros||micros>kMaxRelativeMicros
                ||!vec(fields,4,sample.upper)||!vec(fields,7,sample.lower))return false;
        input.samples[input.count++]=sample;lastMicros=micros;
    }
}

const char* status(TwistAxisStatus value){
    switch(value){
    case TwistAxisStatus::Ready:return "ACCEPTED";
    case TwistAxisStatus::InsufficientSamples:return "INSUFFICIENT_SAMPLES";
    case TwistAxisStatus::InsufficientSweep:return "INSUFFICIENT_SWEEP";
    case TwistAxisStatus::HighWobbleResidual:return "HIGH_WOBBLE_RESIDUAL";
    default:return "INVALID_INPUT";
    }
}
void report(const char* state,const TwistAxisReport* candidate=nullptr,unsigned count=0){
    std::cout.imbue(std::locale::classic());
    std::cout<<"{\"scope\":\"explicit_independent_proximal_directions\",\"status\":\""<<state
             <<"\",\"provenance_verified\":false,\"calibration_applied\":false,\"advisory_only\":true";
    if(candidate){
        // Aggregate only. Never echo epoch, limb, stamps, hint or directions.
        std::cout<<std::fixed<<std::setprecision(10)
                 <<",\"axis_frame\":\"proximal\",\"unit_axis\":["<<candidate->unitAxis.x<<','
                 <<candidate->unitAxis.y<<','<<candidate->unitAxis.z<<']'
                 <<",\"sweep_deg\":"<<candidate->sweepDeg
                 <<",\"rms_wobble_deg\":"<<candidate->rmsWobbleDeg<<",\"sample_count\":"<<count;
    }
    std::cout<<"}\n";
}
void help(){
    std::cout<<"L1 local advisory hinge-axis estimate; no hardware capture, save or Apply.\n"
             <<"Usage: fbt_twist_axis_cli --independent-proximal-directions < input.txt\n"
             <<"The flag acknowledges independently measured proximal-frame directions\n"
             <<"and anatomical sign hint, NOT values reconstructed from the solved pose.\n"
             <<"stdin exact first line VRFUSION_TWIST_AXIS_FIT_V1; next line:\n"
             <<"SCOPE epoch limb hint_x hint_y hint_z\n"
             <<"Then 8..128 rows, each in that exact epoch and limb:\n"
             <<"SAMPLE epoch limb time_us upper_x upper_y upper_z lower_x lower_y lower_z\n"
             <<"Limb: left_knee, right_knee, left_elbow, right_elbow. Positive epoch,\n"
             <<"strictly increasing local sweep time_us in 1..30000000. Directions and\n"
             <<"sign hint are expressed in the same independently measured proximal\n"
             <<"coordinate convention. One space between tokens; terminated LF/CRLF rows.\n"
             <<"The existing estimator requires observable bend, >=30 deg sweep,\n"
             <<"<=12 deg RMS wobble; near-perpendicular sign hints are refused.\n"
             <<"Exit 0: accepted model candidate; 1: fit refused; 2: invalid input/usage.\n"
             <<"Provenance and physical accuracy are not verified; no automatic apply.\n";
}
int fit(const Input& input){
    LimbVec3 hint{};
    if(!vrfusion::LimbNormalize(input.signHint,1e-4,hint)){report("INVALID_INPUT");return 2;}
    FbtTwistAxisCalibrator cal;cal.Begin(input.signHint);
    bool ambiguous=false;
    for(unsigned i=0;i<input.count;++i){
        const auto& s=input.samples[i];LimbVec3 u{},l{},n{};
        // Use the exact same observable-vector thresholds as the real helper.
        if(!vrfusion::LimbNormalize(s.upper,0.05,u)||!vrfusion::LimbNormalize(s.lower,0.05,l)
                ||!vrfusion::LimbNormalize(vrfusion::LimbCross(u,l),FbtTwistAxisCalibrator::kMinBendSin,n)
                ||!cal.Observe(s.upper,s.lower)){
            // Deliberately refuse the whole supplied sweep; no silent sample drops.
            report("INVALID_INPUT");return 2;
        }
        const double alignment=vrfusion::LimbDot(n,hint);
        if(!std::isfinite(alignment)||std::abs(alignment)<=kSignAmbiguity)ambiguous=true;
    }
    if(ambiguous){report("AMBIGUOUS_SIGN");return 1;}
    LimbVec3 out{};
    const TwistAxisReport rep=cal.Finalize(out);
    if(rep.status==TwistAxisStatus::Ready&&rep.committed){
        if(!vrfusion::LimbFinite(out)||!vrfusion::LimbFinite(rep.unitAxis)
                ||vrfusion::LimbDot(out,hint)<=kSignAmbiguity){report("AMBIGUOUS_SIGN");return 1;}
        report(status(rep.status),&rep,input.count);return 0;
    }
    if(rep.status==TwistAxisStatus::Ready){report("INVALID_INPUT");return 2;}
    report(status(rep.status));return rep.status==TwistAxisStatus::InvalidInput?2:1;
}
}
int main(int argc,char** argv){
    try{
        if(argc==2&&std::string_view(argv[1])=="--help"){help();return 0;}
        if(argc!=2||std::string_view(argv[1])!=kConsent){report("INVALID_USAGE");return 2;}
#ifdef _WIN32
        // Process-local binary input prevents Ctrl-Z disguising trailing bytes.
        if(_setmode(_fileno(stdin),_O_BINARY)==-1){report("INVALID_INPUT");return 2;}
#endif
        Input input{};
        if(!readInput(std::cin,input)){report("INVALID_INPUT");return 2;}
        return fit(input);
    }catch(...){report("INVALID_INPUT");return 2;}
}
