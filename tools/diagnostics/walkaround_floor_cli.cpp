// R7 explicit-input advisory floor fit. No device, calibration, persistence or network.
#include "../../driver_vrfusion/src/floor_contact_fit.h"
#include "manual_input.h"
#include <array>
#include <cmath>
#include <iomanip>
#include <iostream>
#include <limits>
#include <locale>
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
namespace parse=vrfusion_diag::manual_input;
using Read=parse::Read;
Read readLine(std::istream& input,std::string& line,std::size_t& total){
    return parse::read_line(input,line,total,kMaxLine,kMaxTotal);
}
template<std::size_t N>
bool split(std::string_view line,std::array<std::string_view,N>& fields){
    return parse::split_exact(line,fields,kMaxToken);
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
            if(!parse::finite_decimal(fields[i],xyz[i])||std::abs(xyz[i])>kMaxCoordinateMetres)return false;
        if(fields[3]!="0"&&fields[3]!="1")return false;
        double weight=0.0;
        if(!parse::finite_decimal(fields[4],weight)||weight<=0.0||weight>1.0)return false;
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
