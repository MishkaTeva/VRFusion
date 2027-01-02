// T4: explicit independent floor/sole references, offline advisory candidate.
#include "../../driver_vrfusion/src/floor_contact_fit.h"
#include "manual_input.h"
#include <array>
#include <cmath>
#include <cstdint>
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
constexpr std::string_view kHeader="VRFUSION_SOLE_CONTACT_V1";
constexpr std::string_view kConsent="--independent-sole-floor";
constexpr std::size_t kMaxRows=256,kMaxLine=192,kMaxTotal=32768,kBins=4;
constexpr uint64_t kMaxStampMs=120000;
constexpr uint64_t kMinDepthMm=1500,kMaxDepthMm=3200,kBinWidthMm=425;
constexpr int64_t kMaxYmm=10000,kMaxOffsetInputMm=200;
constexpr double kRmsLimitM=0.025;
static_assert(kBins==f::SoleContactProfile::kNumBins);

namespace parse=vrfusion_diag::manual_input;
using Read=parse::Read;
Read readLine(std::istream& input,std::string& line,std::size_t& total){
    return parse::read_line(input,line,total,kMaxLine,kMaxTotal);
}
template<std::size_t N>
bool split(std::string_view line,std::array<std::string_view,N>& fields){
    return parse::split_exact(line,fields,32);
}
bool coordinate(std::string_view text,int64_t& value) {
    const bool neg=!text.empty()&&text.front()=='-';
    if(neg)text.remove_prefix(1);
    uint64_t magnitude=0;
    if(!parse::unsigned_integer(text,magnitude)||magnitude>static_cast<uint64_t>(kMaxYmm)||(neg&&magnitude==0))return false;
    value=static_cast<int64_t>(magnitude)*(neg?-1:1);
    return true;
}

// Only fixed reason strings, a line ordinal, and fully parsed aggregate
// bin evidence can enter an explanatory report. No input text or IDs.
struct Diagnostic {
    const char* reason="NO_REJECTION";
    const char* next="VERIFY_CANDIDATE_INDEPENDENTLY";
    std::size_t line=0;
};
struct ParseResult {
    bool accepted=false;
    Diagnostic diagnostic{};
};
struct Input {
    std::array<f::SoleDepthSample,kMaxRows> rows{};
    std::array<std::size_t,kBins> counts{},confidentCounts{};
    std::array<uint64_t,kBins> minDepth{},maxDepth{};
    std::size_t count=0;
    bool lowConfidence=false;
};
ParseResult readSamples(std::istream& input,Input& out) {
    std::string line;line.reserve(kMaxLine);
    std::size_t total=0;
    std::array<std::string_view,2> header{};
    uint64_t epoch=0,last=0;
    if(readLine(input,line,total)!=Read::Line)return {false,{"HEADER_FRAMING","CHECK_HEADER_LINE_AND_NEWLINE",1}};
    if(!split(line,header)||header[0]!=kHeader)return {false,{"HEADER_FORMAT","CHECK_V1_HEADER_AND_EPOCH_FIELDS",1}};
    if(!parse::unsigned_integer(header[1],epoch)||!epoch)return {false,{"HEADER_EPOCH","USE_CANONICAL_NONZERO_EPOCH",1}};
    for(;;) {
        const auto number=out.count+2; // 1-based, including header
        const auto invalid=[number](const char* reason,const char* next){return ParseResult{false,{reason,next,number}};};
        const auto read=readLine(input,line,total);
        if(read==Read::End)return out.count?ParseResult{true,{}}:invalid("NO_SAMPLES","ADD_MEASUREMENT_ROWS");
        if(read!=Read::Line)return invalid("ROW_FRAMING","CHECK_ASCII_LENGTH_AND_NEWLINE");
        if(out.count>=kMaxRows)return invalid("ROW_LIMIT","USE_AT_MOST_256_ROWS");
        std::array<std::string_view,7> fields{};
        uint64_t rowEpoch=0,stamp=0,bin=0,depth=0;
        int64_t foot=0,floor=0;
        if(!split(line,fields))return invalid("ROW_FIELDS","USE_SEVEN_SPACE_SEPARATED_FIELDS");
        if(!parse::unsigned_integer(fields[0],rowEpoch)||rowEpoch!=epoch)return invalid("ROW_EPOCH","USE_HEADER_EPOCH");
        if(!parse::unsigned_integer(fields[1],stamp)||stamp<=last||stamp>kMaxStampMs)return invalid("ROW_TIMESTAMP","USE_INCREASING_1_TO_120000_MS");
        if(!parse::unsigned_integer(fields[2],bin)||bin>=kBins)return invalid("ROW_BIN","USE_BIN_0_TO_3");
        if(!parse::unsigned_integer(fields[3],depth)||depth<kMinDepthMm||depth>kMaxDepthMm)return invalid("ROW_DEPTH","USE_DEPTH_1500_TO_3200_MM");
        if(!coordinate(fields[4],foot))return invalid("ROW_FOOT_REFERENCE","CHECK_CANONICAL_FOOT_Y_MM_RANGE");
        if(!coordinate(fields[5],floor))return invalid("ROW_FLOOR_REFERENCE","CHECK_CANONICAL_FLOOR_Y_MM_RANGE");
        if(fields[6]!="0"&&fields[6]!="1")return invalid("ROW_CONFIDENCE","USE_CONFIDENCE_0_OR_1");
        // Exact interior millimetre boundaries are deliberately not admitted:
        // the existing helper bins double metres and binary division can
        // straddle the mathematical edge. All admitted samples must also
        // agree with that actual helper calculation.
        if(depth!=kMinDepthMm&&depth!=kMaxDepthMm&&(depth-kMinDepthMm)%kBinWidthMm==0)return invalid("DEPTH_BIN_BOUNDARY","AVOID_1925_2350_2775_MM");
        const auto exactBin=static_cast<std::size_t>((std::min)(uint64_t(kBins-1),(depth-kMinDepthMm)/kBinWidthMm));
        const double depthM=static_cast<double>(depth)/1000.0;
        const auto helperWidth=(f::SoleContactProfile::kMaxDepthM-f::SoleContactProfile::kMinDepthM)/static_cast<double>(kBins);
        const auto helperBin=(std::min)(kBins-1,static_cast<std::size_t>((depthM-f::SoleContactProfile::kMinDepthM)/helperWidth));
        if(bin!=exactBin||exactBin!=helperBin)return invalid("DEPTH_BIN_MISMATCH","CHECK_BIN_FOR_DEPTH");
        const int64_t delta=foot-floor; // bounded before subtraction
        if(delta<-kMaxOffsetInputMm||delta>kMaxOffsetInputMm)return invalid("REFERENCE_DIFFERENCE","CHECK_FOOT_MINUS_FLOOR_WITHIN_200_MM");
        const bool confident=fields[6]=="1";
        out.lowConfidence|=!confident;
        out.rows[out.count++]={depthM,static_cast<double>(delta)/1000.0,confident};
        if(!out.counts[exactBin]||depth<out.minDepth[exactBin])out.minDepth[exactBin]=depth;
        if(!out.counts[exactBin]||depth>out.maxDepth[exactBin])out.maxDepth[exactBin]=depth;
        ++out.counts[exactBin];
        if(confident)++out.confidentCounts[exactBin];
        last=stamp;
    }
}
bool covered(const Input& input) {
    for(std::size_t i=0;i<kBins;++i)
        if(input.counts[i]<2||input.minDepth[i]>=input.maxDepth[i])return false;
    return true;
}
struct Candidate {
    f::SoleContactProfile profile;
    double rms=0,maxResidual=0;
};
struct FitResult {
    bool accepted=false;
    Diagnostic diagnostic{};
};
FitResult fit(const Input& input,Candidate& result) {
    // The fallback is not a candidate. No persisted/estimated sole offset is read.
    if(!result.profile.Fit(input.rows.data(),input.count,0.0,kRmsLimitM))
        return {false,{"MODEL_REFUSED","RECHECK_REFERENCE_CONSISTENCY_AND_MODEL_LIMITS"}};
    if(result.profile.UsingFallback()||result.profile.KnotCount()!=kBins)
        return {false,{"CANDIDATE_UNAVAILABLE","RECHECK_MODEL_EVIDENCE"}};
    constexpr double eps=1e-12;
    double prevZ=0,prevY=0;
    for(std::size_t i=0;i<kBins;++i) {
        const auto z=result.profile.KnotDepth(i),y=result.profile.KnotOffset(i);
        if(!std::isfinite(z)||!std::isfinite(y)||
            z<f::SoleContactProfile::kMinDepthM||z>f::SoleContactProfile::kMaxDepthM||
            z<static_cast<double>(input.minDepth[i])/1000.0-eps||
            z>static_cast<double>(input.maxDepth[i])/1000.0+eps||
            std::abs(y)>f::SoleContactProfile::kMaxOffsetM+eps||
            (i&&(z<=prevZ||std::abs(y-prevY)>f::SoleContactProfile::kMaxSlope*(z-prevZ)+eps)))return {false,{"CANDIDATE_CONTRACT","RECHECK_MODEL_EVIDENCE"}};
        prevZ=z;prevY=y;
    }
    double sum=0;
    for(std::size_t i=0;i<input.count;++i) {
        const auto& row=input.rows[i];
        const double residual=std::abs(row.soleOffsetMeters-result.profile.OffsetAt(row.depthMeters));
        if(!std::isfinite(residual))return {false,{"RESIDUAL_NONFINITE","RECHECK_REFERENCE_CONSISTENCY"}};
        sum+=residual*residual;
        result.maxResidual=(std::max)(result.maxResidual,residual);
    }
    result.rms=std::sqrt(sum/static_cast<double>(input.count));
    if(!std::isfinite(result.rms))return {false,{"RESIDUAL_NONFINITE","RECHECK_REFERENCE_CONSISTENCY"}};
    if(result.rms>kRmsLimitM)return {false,{"RESIDUAL_LIMIT","RECHECK_REFERENCE_CONSISTENCY_AND_MODEL_LIMITS"}};
    return {true,{}};
}
void report(const char* status,const Input* input=nullptr,const Candidate* candidate=nullptr,
            const Diagnostic* diagnostic=nullptr) {
    std::cout.imbue(std::locale::classic());
    std::cout<<"{\"scope\":\"explicit_independent_sole_floor_references\",\"status\":\""<<status
             <<"\",\"provenance_verified\":false,\"calibration_applied\":false,\"physical_accuracy_verified\":false,\"safe_boundary_verified\":false";
    if(input&&candidate) {
        std::cout<<std::setprecision(std::numeric_limits<double>::max_digits10)
                 <<",\"used_samples\":"<<input->count<<",\"bin_counts\":[";
        for(std::size_t i=0;i<kBins;++i){if(i)std::cout<<',';std::cout<<input->counts[i];}
        std::cout<<"],\"rms_residual_m\":"<<candidate->rms<<",\"max_residual_m\":"<<candidate->maxResidual
                 <<",\"clamp_outside_observed_knots\":true,\"knots\":[";
        for(std::size_t i=0;i<kBins;++i) {
            if(i)std::cout<<',';
            std::cout<<"{\"depth_m\":"<<candidate->profile.KnotDepth(i)
                     <<",\"offset_m\":"<<candidate->profile.KnotOffset(i)<<'}';
        }
        std::cout<<']';
    }
    if(diagnostic){
        std::cout<<",\"diagnostics\":{\"reason\":\""<<diagnostic->reason<<"\",\"next\":\""<<diagnostic->next<<"\",\"input_line\":";
        if(diagnostic->line)std::cout<<diagnostic->line;else std::cout<<"null";
        // Input is non-null only after complete successful framing and
        // parsing. Refused candidates never emit knots or raw measurements.
        if(input){
            std::cout<<",\"bins\":[";
            for(std::size_t i=0;i<kBins;++i){
                if(i)std::cout<<',';
                const bool distinct=input->counts[i]>=2&&input->minDepth[i]<input->maxDepth[i];
                const char* coverage=input->counts[i]==0?"NO_SAMPLES":input->counts[i]==1?"NEED_SECOND_SAMPLE":distinct?"COVERED":"REPEATED_DEPTH";
                const char* confidence=input->counts[i]==0?"NO_SAMPLES":input->confidentCounts[i]==input->counts[i]?"ALL_CONFIDENT":"LOW_CONFIDENCE_PRESENT";
                std::cout<<"{\"bin\":"<<i<<",\"rows\":"<<input->counts[i]<<",\"confident_rows\":"<<input->confidentCounts[i]
                         <<",\"distinct_depths\":"<<(distinct?"true":"false")<<",\"coverage\":\""<<coverage<<"\",\"confidence\":\""<<confidence<<"\"}";
            }
            std::cout<<']';
        }
        std::cout<<'}';
    }
    std::cout<<"}\n";
}
void help() {
    std::cout<<"T4 offline advisory sole-contact candidate only; no devices or settings writes.\n"
             <<"Usage: sole_contact_cli --independent-sole-floor [--explain] < explicit-input.txt\n"
             <<"Provide independently measured foot/sole reference Y and physical-floor Y in one +Y-up frame, NOT inferred floor or raw Kinect joints.\n"
             <<"Provenance, physical shoe/room accuracy and safe boundaries are NOT verified; never apply automatically.\n"
             <<"Header: VRFUSION_SOLE_CONTACT_V1 epoch; rows: epoch stamp_ms bin depth_mm foot_y_mm floor_y_mm confidence\n"
             <<"All integers canonical; same nonzero epoch, strictly increasing 1..120000 relative ms, 0-based bins 0..3, depth 1500..3200 mm.\n"
             <<"Bin cutoffs 1925/2350/2775 mm excluded; two distinct depths per bin minimum; all confidence flags must be 1.\n"
             <<"At most 256 rows, 192 bytes/row, 32768 bytes total; LF/CRLF and final newline required.\n"
             <<"Y references +/-10000 mm, difference +/-200 mm; model limits +/-40 mm offset, slope <=0.03, RMS <=25 mm (hypotheses).\n"
             <<"Output only accepted candidate knots, residuals and aggregate counts; outside observed knots the helper clamps.\n"
             <<"Optional --explain adds fixed rejection reason and first failing 1-based input line (header=1).\n"
             <<"Fully parsed input adds four bin counts, confidence and distinct-depth coverage, not raw measurements.\n"
             <<"Coverage describes submitted rows, not verified or sufficient physical evidence; any low confidence still refuses.\n"
             <<"Exit 0 accepted candidate, 1 refused, 2 invalid input/usage.\n";
}
}
int main(int argc,char** argv) {
#ifdef _WIN32
    if(_setmode(_fileno(stdin),_O_BINARY)==-1||_setmode(_fileno(stdout),_O_BINARY)==-1)return 2;
#endif
    if(argc==2&&std::string_view(argv[1])=="--help"){help();return 0;}
    const bool explain=argc==3&&std::string_view(argv[1])==kConsent&&std::string_view(argv[2])=="--explain";
    if(!explain&&(argc!=2||std::string_view(argv[1])!=kConsent)){report("INVALID_USAGE");return 2;}
    Input input;
    const auto parsed=readSamples(std::cin,input);
    if(!parsed.accepted){report("INVALID_INPUT",nullptr,nullptr,explain?&parsed.diagnostic:nullptr);return 2;}
    if(input.lowConfidence){
        const Diagnostic d{"LOW_CONFIDENCE_REFUSED","REMEASURE_LOW_CONFIDENCE_BINS"};
        report("LOW_CONFIDENCE_REFUSED",explain?&input:nullptr,nullptr,explain?&d:nullptr);return 1;
    }
    if(!covered(input)){
        const Diagnostic d{"INSUFFICIENT_BIN_EVIDENCE","ADD_TWO_DISTINCT_DEPTHS_PER_UNCOVERED_BIN"};
        report("INSUFFICIENT_BIN_EVIDENCE",explain?&input:nullptr,nullptr,explain?&d:nullptr);return 1;
    }
    Candidate candidate;
    const auto fitted=fit(input,candidate);
    if(!fitted.accepted){report("FIT_REFUSED",explain?&input:nullptr,nullptr,explain?&fitted.diagnostic:nullptr);return 1;}
    report("CANDIDATE_ACCEPTED",&input,&candidate,explain?&fitted.diagnostic:nullptr);return 0;
}
