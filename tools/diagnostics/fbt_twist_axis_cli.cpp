// L1 explicit-input advisory only. No device, calibration, persistence or network.
#include "../../driver_vrfusion/src/fbt_twist_axis.h"
#include "../../driver_vrfusion/src/coordinate_frames.h"
#include "manual_input.h"
#include <array>
#include <cmath>
#include <cstdint>
#include <iomanip>
#include <iostream>
#include <locale>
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
constexpr std::string_view kMarkerConsent="--independent-proximal-markers";
constexpr std::string_view kMarkerHeader="VRFUSION_TWIST_AXIS_MARKERS_V1";
enum class InputMode{Directions,Markers};

constexpr std::size_t kMaxLine=512, kMaxToken=48;
constexpr std::size_t kMaxTotal=(FbtTwistAxisCalibrator::kMaxHistory+2)*(kMaxLine+2);
constexpr std::size_t kMarkerFields=17,kMaxMarkerLine=kMarkerFields*(kMaxToken+1);
constexpr std::size_t kMaxMarkerTotal=(FbtTwistAxisCalibrator::kMaxHistory+2)*(kMaxMarkerLine+2);
constexpr double kMaxMarkerMetres=1000.0,kUnitTolerance=0.001;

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
namespace parse=vrfusion_diag::manual_input;
using Read=parse::Read;
Read readLine(std::istream& input,std::string& line,std::size_t& total,InputMode mode){
    return mode==InputMode::Directions?parse::read_line(input,line,total,kMaxLine,kMaxTotal)
        :parse::read_line(input,line,total,kMaxMarkerLine,kMaxMarkerTotal);
}
template<std::size_t N>
bool split(std::string_view line,std::array<std::string_view,N>& fields){
    return parse::split_exact(line,fields,kMaxToken);
}

bool limb(std::string_view token){
    return token=="left_knee"||token=="right_knee"||token=="left_elbow"||token=="right_elbow";
}
template<std::size_t N>
bool vec(const std::array<std::string_view,N>& fields,std::size_t start,LimbVec3& v){
    return start+2<N&&parse::finite_decimal(fields[start],v.x)&&parse::finite_decimal(fields[start+1],v.y)&&parse::finite_decimal(fields[start+2],v.z);
}

// These are explicit independent measured world markers, not reconstructed
// tracker pose. Use tagged point differences (translation cancels) and a
// proper measured proximal-local -> world rotation, inverted for vectors.
namespace coordinates=vrfusion::coordinates;
struct ProximalLocal{};
using WorldPoint=coordinates::TaggedPoint3<coordinates::OpenVrWorld,coordinates::Metres>;
using WorldFromProximal=coordinates::TaggedQuat<coordinates::OpenVrWorld,ProximalLocal>;
template<std::size_t N>
bool markerPoint(const std::array<std::string_view,N>& fields,std::size_t start,WorldPoint& p){
    LimbVec3 v{};
    if(!vec(fields,start,v)||std::abs(v.x)>kMaxMarkerMetres||std::abs(v.y)>kMaxMarkerMetres||std::abs(v.z)>kMaxMarkerMetres)return false;
    p={v.x,v.y,v.z};return true;
}
bool markerSample(const std::array<std::string_view,kMarkerFields>& fields,Sample& sample){
    WorldPoint proximal{},hinge{},distal{};
    std::array<double,4> q{};
    if(!markerPoint(fields,4,proximal)||!markerPoint(fields,7,hinge)||!markerPoint(fields,10,distal))return false;
    for(std::size_t i=0;i<q.size();++i)
        if(!parse::finite_decimal(fields[i+13],q[i]))return false;
    const double squaredNorm=q[0]*q[0]+q[1]*q[1]+q[2]*q[2]+q[3]*q[3];
    if(!std::isfinite(squaredNorm)||std::abs(squaredNorm-1.0)>kUnitTolerance)return false;
    const auto worldFromProximal=WorldFromProximal::FromComponents(q[0],q[1],q[2],q[3]);
    if(!worldFromProximal)return false;
    const auto proximalFromWorld=worldFromProximal->Inverse();
    const auto upper=proximalFromWorld.Rotate(hinge-proximal);
    const auto lower=proximalFromWorld.Rotate(distal-hinge);
    if(!coordinates::IsFinite(upper)||!coordinates::IsFinite(lower))return false;
    sample={{upper.x,upper.y,upper.z},{lower.x,lower.y,lower.z}};
    // The existing estimator below still rejects short/unobservable vectors,
    // ambiguous sign and insufficient/unstable sweeps, without sample drops.
    return true;
}
template<std::size_t N>
bool sampleScope(const std::array<std::string_view,N>& fields,uint64_t expectedEpoch,
                 const std::string& expectedLimb,uint64_t lastMicros,uint64_t& micros){
    uint64_t epoch=0;
    return fields[0]=="SAMPLE"&&parse::positive_integer(fields[1],epoch)&&epoch==expectedEpoch&&
        fields[2]==expectedLimb&&parse::positive_integer(fields[3],micros)&&micros>lastMicros&&micros<=kMaxRelativeMicros;
}

bool readInput(std::istream& stream,Input& input,InputMode mode){
    std::string line;line.reserve(mode==InputMode::Directions?kMaxLine:kMaxMarkerLine);std::size_t total=0;
    if(readLine(stream,line,total,mode)!=Read::Line||line!=(mode==InputMode::Directions?kHeader:kMarkerHeader))return false;
    if(readLine(stream,line,total,mode)!=Read::Line)return false;
    std::array<std::string_view,6> scope{};
    uint64_t expectedEpoch=0,lastMicros=0;
    if(!split(line,scope)||scope[0]!="SCOPE"||!parse::positive_integer(scope[1],expectedEpoch)
            ||!limb(scope[2])||!vec(scope,3,input.signHint))return false;
    // Copy only the known limb category before reusing the bounded line buffer.
    const std::string expectedLimb(scope[2]);
    for(;;){
        const auto read=readLine(stream,line,total,mode);
        if(read==Read::End)return true;
        if(read!=Read::Line||input.count>=FbtTwistAxisCalibrator::kMaxHistory)return false;
        uint64_t micros=0;
        Sample sample{};
        if(mode==InputMode::Directions){
            std::array<std::string_view,10> fields{};
            if(!split(line,fields)||!sampleScope(fields,expectedEpoch,expectedLimb,lastMicros,micros)||
               !vec(fields,4,sample.upper)||!vec(fields,7,sample.lower))return false;
        }else{
            std::array<std::string_view,kMarkerFields> fields{};
            if(!split(line,fields)||!sampleScope(fields,expectedEpoch,expectedLimb,lastMicros,micros)||
               !markerSample(fields,sample))return false;
        }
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
void report(InputMode mode,const char* state,const TwistAxisReport* candidate=nullptr,unsigned count=0){
    std::cout.imbue(std::locale::classic());
    std::cout<<"{\"scope\":\""<<(mode==InputMode::Directions?"explicit_independent_proximal_directions":"explicit_independent_proximal_markers")
             <<"\",\"status\":\""<<state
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
             <<"Provenance and physical accuracy are not verified; no automatic apply.\n"
             <<"Optional independent marker mode: --independent-proximal-markers\n"
             <<"Header VRFUSION_TWIST_AXIS_MARKERS_V1 and the same SCOPE row.\n"
             <<"Each SAMPLE: epoch limb time_us proximal_xyz hinge_xyz distal_xyz qw qx qy qz\n"
             <<"Three independently measured points in the same declared right-handed world\n"
             <<"frame, metres within +/-1000; quaternion wxyz maps the independently\n"
             <<"measured proximal-local axes into world, squared norm within 0.001 of 1.\n"
             <<"Use the same proximal-local convention and sign hint for the whole sweep.\n"
             <<"The model inverse-rotates hinge-proximal and distal-hinge vectors; absolute\n"
             <<"positions, quaternion, epoch and limb are never echoed. Same estimator gates,\n"
             <<"no inferred provenance or physical calibration/comfort claim.\n";
}
int fit(const Input& input,InputMode mode){
    LimbVec3 hint{};
    if(!vrfusion::LimbNormalize(input.signHint,1e-4,hint)){report(mode,"INVALID_INPUT");return 2;}
    FbtTwistAxisCalibrator cal;cal.Begin(input.signHint);
    bool ambiguous=false;
    for(unsigned i=0;i<input.count;++i){
        const auto& s=input.samples[i];LimbVec3 u{},l{},n{};
        // Use the exact same observable-vector thresholds as the real helper.
        if(!vrfusion::LimbNormalize(s.upper,0.05,u)||!vrfusion::LimbNormalize(s.lower,0.05,l)
                ||!vrfusion::LimbNormalize(vrfusion::LimbCross(u,l),FbtTwistAxisCalibrator::kMinBendSin,n)
                ||!cal.Observe(s.upper,s.lower)){
            // Deliberately refuse the whole supplied sweep; no silent sample drops.
            report(mode,"INVALID_INPUT");return 2;
        }
        const double alignment=vrfusion::LimbDot(n,hint);
        if(!std::isfinite(alignment)||std::abs(alignment)<=kSignAmbiguity)ambiguous=true;
    }
    if(ambiguous){report(mode,"AMBIGUOUS_SIGN");return 1;}
    LimbVec3 out{};
    const TwistAxisReport rep=cal.Finalize(out);
    if(rep.status==TwistAxisStatus::Ready&&rep.committed){
        if(!vrfusion::LimbFinite(out)||!vrfusion::LimbFinite(rep.unitAxis)
                ||vrfusion::LimbDot(out,hint)<=kSignAmbiguity){report(mode,"AMBIGUOUS_SIGN");return 1;}
        report(mode,status(rep.status),&rep,input.count);return 0;
    }
    if(rep.status==TwistAxisStatus::Ready){report(mode,"INVALID_INPUT");return 2;}
    report(mode,status(rep.status));return rep.status==TwistAxisStatus::InvalidInput?2:1;
}
}
int main(int argc,char** argv){
    const InputMode mode=argc==2&&std::string_view(argv[1])==kMarkerConsent?InputMode::Markers:InputMode::Directions;
    try{
        if(argc==2&&std::string_view(argv[1])=="--help"){help();return 0;}
        if(mode==InputMode::Directions&&(argc!=2||std::string_view(argv[1])!=kConsent)){report(mode,"INVALID_USAGE");return 2;}
#ifdef _WIN32
        // Process-local binary input prevents Ctrl-Z disguising trailing bytes.
        if(_setmode(_fileno(stdin),_O_BINARY)==-1){report(mode,"INVALID_INPUT");return 2;}
#endif
        Input input{};
        if(!readInput(std::cin,input,mode)){report(mode,"INVALID_INPUT");return 2;}
        return fit(input,mode);
    }catch(...){report(mode,"INVALID_INPUT");return 2;}
}
