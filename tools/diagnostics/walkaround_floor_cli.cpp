// R7 explicit-input advisory floor fit. No device, calibration, persistence or network.
#include "../../driver_vrfusion/src/floor_contact_fit.h"
#include <array>
#include <cmath>
#include <iomanip>
#include <iostream>
#include <limits>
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
namespace f=vrfusion_fbt;
constexpr std::string_view kHeader="VRFUSION_FLOOR_FIT_V1";
constexpr std::string_view kConsent="--independent-floor-points";
constexpr std::size_t kMinRows=4, kMaxRows=256, kMaxLine=256, kMaxToken=48;
constexpr std::size_t kMaxTotal=(kMaxRows+1)*(kMaxLine+2);
constexpr double kMaxCoordinateMetres=1000.0;

// Exact LF or CRLF framing; a trailing partial record is not a measurement.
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

// Exactly five nonempty fields, separated by one ASCII space.
bool split(std::string_view line,std::array<std::string_view,5>& fields){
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

// Same explicit grammar as the local neck diagnostic: decimal and optional
// exponent only, no NaN/Inf, hex, suffix, partial parse or nonzero underflow.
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
    return !parser.fail()&&parser.eof()&&std::isfinite(value)&&(!nonzero||value!=0.0);
}

bool readSamples(std::istream& input,std::array<f::FloorContactSample,kMaxRows>& samples,
                 std::size_t& count){
    std::string line;line.reserve(kMaxLine);
    std::size_t total=0;
    if(readLine(input,line,total)!=Read::Line||line!=kHeader)return false;
    for(;;){
        const auto read=readLine(input,line,total);
        if(read==Read::End)return count>=kMinRows;
        if(read!=Read::Line||count>=kMaxRows)return false;
        std::array<std::string_view,5> fields{};
        if(!split(line,fields))return false;
        std::array<double,3> xyz{};
        for(std::size_t i=0;i<xyz.size();++i)
            if(!finiteDecimal(fields[i],xyz[i])||std::abs(xyz[i])>kMaxCoordinateMetres)return false;
        if(fields[3]!="0"&&fields[3]!="1")return false;
        double weight=0.0;
        if(!finiteDecimal(fields[4],weight)||weight<=0.0||weight>1.0)return false;
        samples[count++]={{xyz[0],xyz[1],xyz[2]},fields[3]=="1",weight};
    }
}

bool finiteCandidate(const f::FloorFitResult& r){
    return r.accepted&&std::isfinite(r.plane.slopeX)&&std::isfinite(r.plane.slopeZ)
        &&std::isfinite(r.plane.offsetY)&&std::isfinite(r.rmsMeters)
        &&std::isfinite(r.maxAbsResidualMeters)&&std::isfinite(r.minorSpreadMeters)
        &&std::isfinite(r.tiltDegrees);
}

void report(const char* status,const f::FloorFitResult* r=nullptr){
    std::cout.imbue(std::locale::classic());
    std::cout<<"{\"scope\":\"explicit_independent_floor_contacts\",\"status\":\""<<status
             <<"\",\"provenance_verified\":false,\"calibration_applied\":false,\"safe_boundary_verified\":false";
    if(r){
        std::cout<<std::setprecision(std::numeric_limits<double>::max_digits10)
                 <<",\"slope_x\":"<<r->plane.slopeX
                 <<",\"slope_z\":"<<r->plane.slopeZ
                 <<",\"offset_y_m\":"<<r->plane.offsetY
                 <<",\"used_samples\":"<<r->usedSamples
                 <<",\"rms_residual_m\":"<<r->rmsMeters
                 <<",\"max_residual_m\":"<<r->maxAbsResidualMeters
                 <<",\"minor_spread_m\":"<<r->minorSpreadMeters
                 <<",\"tilt_deg\":"<<r->tiltDegrees;
    }
    std::cout<<"}\n";
}

void help(){
    std::cout<<"R7 local advisory floor fit; no devices, calibration, file search or saves.\n"
             <<"Usage: walkaround_floor_cli --independent-floor-points < explicit-input.txt\n"
             <<"This flag acknowledges independently measured floor contact points,\n"
             <<"not raw Kinect joints, estimated avatar foot poses or inferred floor height.\n"
             <<"All contacts must be in metres in one consistent +Y-up frame.\n"
             <<"Provenance, physical accuracy and safe boundaries are NOT verified.\n"
             <<"Do not apply automatically or treat a fit as a chaperone/safety boundary.\n"
             <<"stdin: exact first line VRFUSION_FLOOR_FIT_V1; 4..256 terminated rows:\n"
             <<"x_m y_m z_m confidence weight\n"
             <<"Coordinates finite within +/-1000 m; confidence exactly 0 or 1;\n"
             <<"weight in (0,1]. One ASCII space between fields, LF/CRLF, final LF.\n"
             <<"Fixed model thresholds: >=3 confident samples, >=0.15 m minor spread,\n"
             <<"<=0.025 m RMS, <=0.060 m max residual, <=15 deg tilt (prototype).\n"
             <<"Candidate equation: y = slope_x*x + slope_z*z + offset_y_m.\n"
             <<"Exit 0: accepted model candidate, 1: fit refused, 2: invalid input/usage.\n";
}
}

int main(int argc,char** argv){
    try{
        if(argc==2&&std::string_view(argv[1])=="--help"){help();return 0;}
        if(argc!=2||std::string_view(argv[1])!=kConsent){report("INVALID_USAGE");return 2;}
#ifdef _WIN32
        // Prevent Ctrl-Z text-mode EOF and implicit CRLF translation.
        if(_setmode(_fileno(stdin),_O_BINARY)==-1){report("INVALID_INPUT");return 2;}
#endif
        std::array<f::FloorContactSample,kMaxRows> samples{};
        std::size_t count=0;
        if(!readSamples(std::cin,samples,count)){report("INVALID_INPUT");return 2;}
        // Previous plane is inert and never reported on refusal; no caller or
        // driver state is read. The fit's unmodified fixed defaults are used.
        const auto result=f::FitWalkAroundFloorPlane(samples.data(),count,{});
        if(finiteCandidate(result)){report("ACCEPTED",&result);return 0;}
        report("FIT_REFUSED");return 1;
    }catch(...){report("INVALID_INPUT");return 2;}
}
