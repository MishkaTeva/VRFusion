// F2 explicit-input model fit. No device, calibration, persistence or network.
#include "neck_offset_fit.h"
#include "manual_input.h"
#include <array>
#include <cmath>
#include <cstdint>
#include <iomanip>
#include <iostream>
#include <locale>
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
constexpr std::string_view kCompareHeader="VRFUSION_NECK_COMPARE_V1";
constexpr std::string_view kCompare="--compare-fixed-offsets";
constexpr std::string_view kConsent="--independent-marker-model";
constexpr std::size_t kMaxLine=512, kMaxToken=48;
constexpr std::size_t kMaxTotal=(n::kMaxSamples+1)*(kMaxLine+2);
constexpr double kUnitTolerance=0.001; // absolute squared-norm error

namespace parse=vrfusion_diag::manual_input;
using Read=parse::Read;
Read readLine(std::istream& input,std::string& line,std::size_t& total,bool compare){
    return parse::read_line(input,line,total,kMaxLine,kMaxTotal+(compare?kMaxLine+2:0));
}
template<std::size_t N>
bool split(std::string_view line,std::array<std::string_view,N>& fields){
    return parse::split_exact(line,fields,kMaxToken);
}

struct Offsets { double saved=0.,draft=0.; };
bool readSamples(std::istream& input,std::vector<n::Sample>& samples,Offsets* offsets){
    std::string line;line.reserve(kMaxLine);
    std::size_t total=0;
    const bool compare=offsets!=nullptr;
    if(readLine(input,line,total,compare)!=Read::Line||line!=(compare?kCompareHeader:kHeader))return false;
    if(offsets){
        std::array<std::string_view,3> fields{};
        if(readLine(input,line,total,compare)!=Read::Line||!split(line,fields)||fields[0]!="OFFSETS_M"||
           !parse::finite_decimal(fields[1],offsets->saved)||!parse::finite_decimal(fields[2],offsets->draft))
            return false;
    }
    uint64_t expectedEpoch=0,lastMicros=0;
    for(;;){
        const auto read=readLine(input,line,total,compare);
        if(read==Read::End)return samples.size()>=n::kMinSamples;
        if(read!=Read::Line||samples.size()>=n::kMaxSamples)return false;
        std::array<std::string_view,12> fields{};
        if(!split(line,fields))return false;
        uint64_t epoch=0,micros=0;
        if(!parse::positive_integer(fields[0],epoch)||!parse::positive_integer(fields[1],micros)
                ||(expectedEpoch&&epoch!=expectedEpoch)||micros<=lastMicros)return false;
        std::array<double,10> value{};
        for(std::size_t i=0;i<value.size();++i)
            if(!parse::finite_decimal(fields[i+2],value[i]))return false;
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
void reportComparison(const char* state,const n::FixedComparison* comparison=nullptr){
    std::cout.imbue(std::locale::classic());
    std::cout<<"{\"scope\":\"explicit_independent_marker_fixed_offsets\",\"status\":\""<<state
             <<"\",\"provenance_verified\":false,\"calibration_applied\":false,\"offsets_refit\":false";
    if(comparison){
        const auto& a=comparison->saved;const auto& b=comparison->draft;
        std::cout<<std::fixed<<std::setprecision(10)
                 <<",\"saved_rms_residual_m\":"<<a.rmsResidualMetres
                 <<",\"saved_max_residual_m\":"<<a.maxResidualMetres
                 <<",\"saved_passes_model_limits\":"<<(a.passesModelLimits?"true":"false")
                 <<",\"draft_rms_residual_m\":"<<b.rmsResidualMetres
                 <<",\"draft_max_residual_m\":"<<b.maxResidualMetres
                 <<",\"draft_passes_model_limits\":"<<(b.passesModelLimits?"true":"false")
                 <<",\"draft_minus_saved_rms_m\":"<<b.rmsResidualMetres-a.rmsResidualMetres
                 <<",\"draft_minus_saved_max_m\":"<<b.maxResidualMetres-a.maxResidualMetres;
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
             <<"Exit 0: accepted model candidate, 1: fit refused, 2: invalid input/usage.\n"
             <<"Optional fixed-offset A/B comparison (no offset fit or recommendation):\n"
             <<"neck_offset_cli --independent-marker-model --compare-fixed-offsets < explicit-input.txt\n"
             <<"First line VRFUSION_NECK_COMPARE_V1, second line OFFSETS_M <saved> <draft>\n"
             <<"(both in metres, 0..0.25), then the same independent marker rows.\n"
             <<"Only an unknown stationary pivot is centered separately for each offset.\n"
             <<"COMPARISON_READY (exit 0) reports RMS/max residuals and whether each\n"
             <<"passes the 4/10 mm model limits; both may fail. Delta is draft minus saved.\n"
             <<"Neither physical accuracy nor suitability for applying either is verified.\n";
}
}

int main(int argc,char** argv){
    const bool compare=argc==3&&std::string_view(argv[1])==kConsent&&std::string_view(argv[2])==kCompare;
    try{
        if(argc==2&&std::string_view(argv[1])=="--help"){help();return 0;}
        if(!compare&&(argc!=2||std::string_view(argv[1])!=kConsent)){report("INVALID_USAGE");return 2;}
#ifdef _WIN32
        // Text input mode can treat Ctrl-Z as EOF and hide trailing bytes.
        // Set only this process's stdin stream to binary for exact framing.
        if(_setmode(_fileno(stdin),_O_BINARY)==-1){
            if(compare)reportComparison("INVALID_INPUT");else report("INVALID_INPUT");
            return 2;
        }
#endif
        std::vector<n::Sample> samples;samples.reserve(n::kMaxSamples);
        Offsets offsets{};
        if(!readSamples(std::cin,samples,compare?&offsets:nullptr)){
            if(compare)reportComparison("INVALID_INPUT");else report("INVALID_INPUT");
            return 2;
        }
        if(compare){
            const auto result=n::CompareFixedOffsets(samples.data(),samples.size(),offsets.saved,offsets.draft);
            if(result.status==n::Status::Accepted&&result.comparison){
                reportComparison("COMPARISON_READY",&*result.comparison);return 0;
            }
            if(result.status==n::Status::Accepted){reportComparison("INVALID_INPUT");return 2;}
            reportComparison(status(result.status));
            return result.status==n::Status::InvalidInput?2:1;
        }
        const auto result=n::Fit(samples.data(),samples.size());
        if(result.status==n::Status::Accepted&&result.candidate){
            report(status(result.status),&*result.candidate);return 0;
        }
        if(result.status==n::Status::Accepted){report("INVALID_INPUT");return 2;}
        report(status(result.status));
        return result.status==n::Status::InvalidInput?2:1;
    }catch(...){if(compare)reportComparison("INVALID_INPUT");else report("INVALID_INPUT");return 2;}
}
