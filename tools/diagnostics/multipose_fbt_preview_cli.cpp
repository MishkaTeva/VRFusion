// B1 offline explicit-input preview. No device, calibration, persistence or network.
#include "../../driver_vrfusion/src/multipose_fbt_calibration.h"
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
using namespace vrfusion;
constexpr std::string_view kHeader="VRFUSION_MULTIPOSE_FBT_V1";
constexpr std::string_view kFrame="FRAME unmirrored_unswapped_world_metres";
constexpr std::string_view kConsent="--independent-targets";
constexpr size_t kMaxPerPose=32, kMaxRows=3*kMaxPerPose;
constexpr size_t kFields=3+8*18, kMaxToken=48, kMaxLine=kFields*(kMaxToken+1);
constexpr size_t kMaxTotal=(kMaxRows+4)*(kMaxLine+2);
constexpr uint64_t kMaxCaptureSpanMs=600000;
constexpr double kMaxCoordinateM=100.;
constexpr double kMinAxisCosine=0.984807753012208; // cos(10 degrees), conservative offline hold

enum class Read { Line, End, Invalid };
Read readLine(std::istream& stream,std::string& line,size_t& total){
    line.clear();
    for(;;){
        const int c=stream.get();
        if(c==std::char_traits<char>::eof())
            return stream.eof()&&!stream.bad()&&line.empty()?Read::End:Read::Invalid;
        if(++total>kMaxTotal)return Read::Invalid;
        if(c=='\n'){
            if(!line.empty()&&line.back()=='\r')line.pop_back();
            return Read::Line;
        }
        if(line.size()>=kMaxLine||(!line.empty()&&line.back()=='\r')||
                (c!='\r'&&(c<0x20||c>0x7e)))return Read::Invalid;
        line.push_back(static_cast<char>(c));
    }
}

bool split(std::string_view line,std::array<std::string_view,kFields>& fields){
    size_t start=0;
    for(size_t i=0;i<fields.size();++i){
        size_t end=line.find(' ',start);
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
// Strict decimal/exponent grammar; reject nonzero underflow, overflow and
// partial parse, including the subsequent conversion to the native float type.
bool real(std::string_view token,double maxAbs,float& value){
    if(token.empty())return false;
    size_t i=0,digits=0;bool nonzero=false;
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
    double parsed=0.;std::istringstream parser{std::string(token)};
    parser.imbue(std::locale::classic());parser>>std::noskipws>>parsed;
    if(parser.fail()||!parser.eof()||!std::isfinite(parsed)||std::abs(parsed)>maxAbs)return false;
    value=static_cast<float>(parsed);
    return std::isfinite(value)&&(!nonzero||value!=0.f);
}
bool point(const std::array<std::string_view,kFields>& fields,size_t& pos,double bound,FbtPoint3& v){
    return real(fields[pos++],bound,v.x)&&real(fields[pos++],bound,v.y)&&real(fields[pos++],bound,v.z);
}

bool decode(std::string_view line,uint64_t& epoch,MultiPoseSample& sample){
    std::array<std::string_view,kFields> f{};
    if(!split(line,f)||!positiveInteger(f[0],epoch)||!positiveInteger(f[1],sample.timestampMs))return false;
    if(f[2]=="tpose")sample.kind=CalibrationPoseKind::TPose;
    else if(f[2]=="half_squat")sample.kind=CalibrationPoseKind::HalfSquat;
    else if(f[2]=="step")sample.kind=CalibrationPoseKind::Step;
    else return false;
    size_t pos=3;
    for(size_t i=0;i<8;++i){
        if(!point(f,pos,kMaxCoordinateM,sample.joints[i])||!point(f,pos,kMaxCoordinateM,sample.proximal[i])||
           !point(f,pos,1.,sample.axes[i].right)||!point(f,pos,1.,sample.axes[i].up)||
           !point(f,pos,1.,sample.axes[i].forward)||!point(f,pos,kMaxCoordinateM,sample.targets[i]))return false;
    }
    // This format is canonical unmirrored and unswapped; every row explicitly
    // asserts all eight measurements are valid. The fitter validates geometry.
    sample.poseValid=true;
    return pos==f.size();
}

bool axisClose(FbtPoint3 a,FbtPoint3 b){
    const double squaredNormProduct=static_cast<double>(FbtDot(a,a))*FbtDot(b,b);
    const double dot=FbtDot(a,b);
    return std::isfinite(squaredNormProduct)&&squaredNormProduct>0.&&std::isfinite(dot)&&
        dot>=kMinAxisCosine*std::sqrt(squaredNormProduct);
}

bool closeToReference(const MultiPoseSample& sample,const MultiPoseSample& reference){
    // The fitter can restart an unstable capture in live use. Here a batch is
    // immutable, so reject rather than silently discard/restart any supplied row.
    for(size_t i=0;i<8;++i)
        if(FbtLength(sample.joints[i],reference.joints[i])>MultiPoseFbtCalibrator::kMaxSampleMotionM||
           FbtLength(sample.proximal[i],reference.proximal[i])>MultiPoseFbtCalibrator::kMaxSampleMotionM||
           FbtLength(sample.targets[i],reference.targets[i])>MultiPoseFbtCalibrator::kMaxSampleMotionM||
           !axisClose(sample.axes[i].right,reference.axes[i].right)||
           !axisClose(sample.axes[i].up,reference.axes[i].up)||
           !axisClose(sample.axes[i].forward,reference.axes[i].forward))return false;
    return true;
}

bool readCapture(std::istream& stream,MultiPoseFbtCalibrator& calibrator){
    std::string line;line.reserve(kMaxLine);size_t total=0;
    if(readLine(stream,line,total)!=Read::Line||line!=kHeader||
       readLine(stream,line,total)!=Read::Line||line!=kFrame)return false;
    FbtProfile profile{};FbtOffsets prior{};
    const std::string profilePrefix="PROFILE ",priorPrefix="PRIOR_CM ";
    if(readLine(stream,line,total)!=Read::Line||line.rfind(profilePrefix,0)!=0)return false;
    const auto profileText=line.substr(profilePrefix.size());
    if(!ParseFbtProfile(profileText,profile)||FormatFbtProfile(profile)!=profileText)return false;
    if(readLine(stream,line,total)!=Read::Line||line.rfind(priorPrefix,0)!=0)return false;
    const auto priorText=line.substr(priorPrefix.size());
    if(!ParseFbtOffsets(priorText,prior)||FormatFbtOffsets(prior)!=priorText)return false;
    calibrator.Begin(profile,prior);
    uint64_t epoch=0,firstMs=0,lastMs=0;
    size_t stage=0,count=0,rows=0;
    MultiPoseSample reference{};
    for(;;){
        const auto result=readLine(stream,line,total);
        if(result==Read::End)return stage==2&&count>=MultiPoseFbtCalibrator::kMinSamplesPerPose&&
            calibrator.CompletedPoseMask()==MultiPoseFbtCalibrator::kRequiredPoseMask;
        if(result!=Read::Line||rows>=kMaxRows)return false;
        MultiPoseSample sample{};uint64_t rowEpoch=0;
        if(!decode(line,rowEpoch,sample)||(epoch&&epoch!=rowEpoch)||sample.timestampMs<=lastMs)return false;
        if(!epoch){epoch=rowEpoch;firstMs=sample.timestampMs;}
        if(sample.timestampMs-firstMs>kMaxCaptureSpanMs)return false;
        const size_t kind=static_cast<size_t>(sample.kind);
        if(kind!=stage){
            if(kind!=stage+1||count<MultiPoseFbtCalibrator::kMinSamplesPerPose||
               !(calibrator.CompletedPoseMask()&(1u<<stage)))return false;
            stage=kind;count=0;
        }
        if(count>=kMaxPerPose)return false;
        if(count){
            if(sample.timestampMs-lastMs>MultiPoseFbtCalibrator::kMaxGapMs||!closeToReference(sample,reference))return false;
        }else reference=sample;
        const bool completed=calibrator.Observe(sample);
        if(calibrator.Status()!=MultiPoseStatus::Capturing)return false;
        ++count;++rows;lastMs=sample.timestampMs;
        if(completed!=(count>=MultiPoseFbtCalibrator::kMinSamplesPerPose&&
                       lastMs-reference.timestampMs>=MultiPoseFbtCalibrator::kMinSpanMs))return false;
    }
}

bool validProposal(const MultiPoseReport& fit,const FbtOffsets& offsets){
    if(fit.completedPoseMask!=MultiPoseFbtCalibrator::kRequiredPoseMask||fit.badTrackerMask!=0||
       fit.proposedOffsets!=offsets)return false;
    for(size_t i=0;i<offsets.size();++i){
        if(!ValidFbtOffset(offsets[i])||!std::isfinite(fit.trackerRmsM[i])||fit.trackerRmsM[i]<0.f||
           fit.trackerRmsM[i]>MultiPoseFbtCalibrator::kMaxTrackerRmsM||
           !std::isfinite(fit.trackerPoseSpreadM[i])||fit.trackerPoseSpreadM[i]<0.f||
           fit.trackerPoseSpreadM[i]>MultiPoseFbtCalibrator::kMaxPoseSpreadM)return false;
    }
    return true;
}
void report(const char* status,const MultiPoseReport* fit=nullptr,const FbtOffsets* proposal=nullptr){
    std::ostringstream s;s.imbue(std::locale::classic());
    s<<"{\"schema_version\":1,\"scope\":\"offline_explicit_independent_targets\",\"status\":\""<<status
     <<"\",\"provenance_verified\":false,\"preview\":true,\"calibration_applied\":false";
    if(fit)s<<",\"completed_pose_mask\":"<<static_cast<unsigned>(fit->completedPoseMask)<<",\"bad_tracker_mask\":"<<fit->badTrackerMask;
    if(proposal&&fit){
        s<<",\"proposed_offsets_cm\":[";
        for(size_t i=0;i<proposal->size();++i){if(i)s<<',';const auto& v=(*proposal)[i];s<<'['<<v[0]<<','<<v[1]<<','<<v[2]<<']';}
        s<<"],\"tracker_rms_m\":["<<std::fixed<<std::setprecision(9);
        for(size_t i=0;i<8;++i){if(i)s<<',';s<<fit->trackerRmsM[i];}
        s<<"],\"tracker_pose_spread_m\":[";
        for(size_t i=0;i<8;++i){if(i)s<<',';s<<fit->trackerPoseSpreadM[i];}
        s<<']';
    }
    s<<"}\n";std::cout<<s.str();
}
void help(){
    std::cout<<"B1 offline preview only; no device, calibration, apply or save.\n"
             <<"Usage: multipose_fbt_preview_cli --independent-targets < explicit-input.txt\n"
             <<"The flag declares every target is an independently measured reference anchor,\n"
             <<"not a VRFusion-computed tracker position (circular). Provenance, pose labels\n"
             <<"and physical accuracy are not verified; do not apply automatically.\n"
             <<"stdin exact lines: VRFUSION_MULTIPOSE_FBT_V1\n"
             <<"FRAME unmirrored_unswapped_world_metres\nPROFILE p0,p1,...,p7\nPRIOR_CM dx0,dy0,dz0,...,dx7,dy7,dz7\n"
             <<"Canonical decimal profile 0..100 percent; valid prior offsets in integer cm.\n"
             <<"Then 6..32 terminated rows per pose, in order tpose, half_squat, step.\n"
             <<"Each row: epoch time_ms pose then 18 numeric fields for each of 8 trackers:\n"
             <<"joint_xyz proximal_xyz axis_right_xyz axis_up_xyz axis_forward_xyz target_xyz\n"
             <<"Tracker order: hip chest left_foot right_foot left_knee right_knee left_elbow right_elbow.\n"
             <<"All points in one unmirrored unswapped world frame, metres, |coordinate|<=100;\n"
             <<"axes unit anatomical vectors, forward=up cross right. All measurements valid.\n"
             <<"One positive epoch; strictly increasing positive milliseconds, capture <=600s;\n"
             <<"each pose spans >=150ms, gap <=400ms; joint/proximal/target within 6cm and\n"
             <<"each anatomical axis within 10 degrees of its first sample (offline hold).\n"
             <<"One ASCII space between fields; LF/CRLF, EOF after final line; no trailing data.\n"
             <<"Exit 0: complete model preview; 1: fit refused; 2: invalid input/usage.\n";
}
}

int main(int argc,char** argv){
    try{
        if(argc==2&&std::string_view(argv[1])=="--help"){help();return 0;}
        if(argc!=2||std::string_view(argv[1])!=kConsent){report("invalid_usage");return 2;}
#ifdef _WIN32
        if(_setmode(_fileno(stdin),_O_BINARY)==-1){report("invalid_input");return 2;}
#endif
        MultiPoseFbtCalibrator calibrator;
        if(!readCapture(std::cin,calibrator)){report("invalid_input");return 2;}
        // Finalize once into local scratch; never use calibration outputs as
        // persistent or live driver state and never bypass the large-delta guard.
        FbtProfile scratchProfile{};FbtOffsets scratchOffsets{};
        const auto fit=calibrator.Finalize(scratchProfile,scratchOffsets);
        if(fit.status==MultiPoseStatus::Ready&&fit.committed&&validProposal(fit,scratchOffsets)){
            report(MultiPoseStatusName(fit.status),&fit,&scratchOffsets);return 0;
        }
        if(fit.status==MultiPoseStatus::Ready||fit.committed){report("invalid_input");return 2;}
        report(MultiPoseStatusName(fit.status),&fit);return 1;
    }catch(...){report("invalid_input");return 2;}
}
