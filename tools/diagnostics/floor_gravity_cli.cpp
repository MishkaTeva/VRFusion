// F2 explicit independent floor/up-direction observation. No device or persistence.
#include "floor_gravity_check.h"
#include <array>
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
namespace d=vrfusion_diag;
constexpr std::string_view kHeader="VRFUSION_FLOOR_GRAVITY_V1";
constexpr std::string_view kConsent="--independent-same-frame-vectors";
constexpr std::size_t kMaxLine=192, kMaxToken=48;

// Exactly one terminated printable ASCII line, LF or CRLF. Each read is
// bounded; nothing ever searches a file or interprets a path from the input.
bool readLine(std::istream& input,std::string& line){
    line.clear();
    for(;;){
        const int c=input.get();
        if(c==std::char_traits<char>::eof())return false;
        if(c=='\n'){
            if(!line.empty()&&line.back()=='\r')line.pop_back();
            return true;
        }
        if(line.size()>=kMaxLine||(!line.empty()&&line.back()=='\r')||
                (c!='\r'&&(c<0x20||c>0x7e)))return false;
        line.push_back(static_cast<char>(c));
    }
}
bool digit(char c){return c>='0'&&c<='9';}

// Full decimal/exponent grammar, classic locale, finite value; reject
// nonzero underflow to zero as well as overflows, NaN and infinity.
bool finiteDecimal(std::string_view token,double& value){
    if(token.empty()||token.size()>kMaxToken)return false;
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

bool vectorRow(std::string_view line,std::string_view label,d::FloorGravityVec3& vector){
    if(line.size()<=label.size()||line.substr(0,label.size())!=label||line[label.size()]!=' ')return false;
    std::array<double,3> values{};
    std::size_t start=label.size()+1;
    for(std::size_t i=0;i<values.size();++i){
        std::size_t end=line.find(' ',start);
        if(i+1==values.size()){
            if(end!=std::string_view::npos)return false;
            end=line.size();
        }else if(end==std::string_view::npos)return false;
        if(end<=start||!finiteDecimal(line.substr(start,end-start),values[i]))return false;
        start=end+1;
    }
    vector={values[0],values[1],values[2]};
    return true;
}

bool readVectors(std::istream& input,d::FloorGravityVec3& floor,d::FloorGravityVec3& imuUp){
    std::string line;line.reserve(kMaxLine);
    if(!readLine(input,line)||line!=kHeader)return false;
    if(!readLine(input,line)||!vectorRow(line,"floor_normal",floor))return false;
    if(!readLine(input,line)||!vectorRow(line,"imu_up",imuUp))return false;
    return input.get()==std::char_traits<char>::eof()&&input.eof()&&!input.bad();
}

const char* status(d::FloorGravityStatus value){
    switch(value){
    case d::FloorGravityStatus::Consistent:return "CONSISTENT";
    case d::FloorGravityStatus::WarningSkew:return "WARNING_SKEW";
    case d::FloorGravityStatus::CriticalDiscrepancy:return "CRITICAL_DISCREPANCY";
    case d::FloorGravityStatus::Unknown:
    case d::FloorGravityStatus::InvalidInput:return "INVALID_INPUT";
    }
    return "INVALID_INPUT";
}

void report(const char* state,const d::FloorGravityReport* result=nullptr){
    // Construct one complete JSON object after the entire input is validated.
    // No original vector or claimed provenance is included.
    std::ostringstream json;
    json.imbue(std::locale::classic());
    json<<"{\"scope\":\"explicit_independent_same_frame\",\"status\":\""<<state
        <<"\",\"angle_deg\":";
    if(result)json<<std::setprecision(std::numeric_limits<double>::max_digits10)<<result->angleDeg;
    else json<<"null";
    json<<",\"provenance_verified\":false,\"mutatesSavedFloor\":false}\n";
    std::cout<<json.str();
}
void help(){
    std::cout<<"F2 local advisory floor vs gravity reference; no device access or calibration writes.\n"
             <<"Usage: floor_gravity_cli --independent-same-frame-vectors < explicit-input.txt\n"
             <<"The flag acknowledges independently measured directions, already expressed\n"
             <<"in the same physical coordinate frame. Do not compare a reference derived\n"
             <<"from the floor being checked. imu_up means UP (opposite gravity-down).\n"
             <<"stdin: exact three terminated ASCII lines, then EOF:\n"
             <<"VRFUSION_FLOOR_GRAVITY_V1\nfloor_normal x y z\nimu_up x y z\n"
             <<"Use one ASCII space between fields; LF/CRLF; finite decimal components.\n"
             <<"Provenance and physical accuracy are not verified; thresholds 3 and 8 degrees\n"
             <<"are engineering hypotheses. Do not apply automatically.\n"
             <<"Exit 0: consistent; 1: warning/critical discrepancy; 2: invalid input/usage.\n";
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
        d::FloorGravityVec3 floor{},imuUp{};
        if(!readVectors(std::cin,floor,imuUp)){report("INVALID_INPUT");return 2;}
        const auto result=d::CheckFloorVsGravity(floor,imuUp);
        switch(result.status){
        case d::FloorGravityStatus::Consistent:
        case d::FloorGravityStatus::WarningSkew:
        case d::FloorGravityStatus::CriticalDiscrepancy:
            if(!std::isfinite(result.angleDeg)||result.mutatesSavedFloor){
                report("INVALID_INPUT");return 2;
            }
            report(status(result.status),&result);
            return result.status==d::FloorGravityStatus::Consistent?0:1;
        default:report("INVALID_INPUT");return 2;
        }
    }catch(...){report("INVALID_INPUT");return 2;}
}
