#include "../../driver_vrfusion/src/lens_calibration_preview.h"

#include <cstring>
#include <array>
#include <charconv>
#include <iomanip>
#include <iostream>
#include <limits>
#include <locale>
#include <string>
#include <string_view>
#include <vector>
#ifdef _WIN32
#include <cstdio>
#include <fcntl.h>
#include <io.h>
#endif

using namespace vrfusion::lens_preview;

namespace {

std::vector<Correspondence> MakeSyntheticPoints(const RadialCoeffs& truth, size_t count) {
    std::vector<Correspondence> pts;
    pts.reserve(count);
    for (size_t i = 0; i < count; ++i) {
        const double r = 0.15 + (truth.maxR - 0.15) * (static_cast<double>(i) / static_cast<double>(count - 1));
        pts.push_back({r, ForwardRadius(truth, r)});
    }
    return pts;
}

// Never prints raw phoneId, mountId, generation, epoch, or arbitrary user args.
void PrintFit(const char* label, const FitResult& r) {
    std::cout << std::fixed << std::setprecision(8)
              << "label=" << label
              << " valid=" << (r.valid ? 1 : 0)
              << " non_identity_preview=" << (r.nonIdentityPreview ? 1 : 0)
              << " reject=" << RejectReasonName(r.reason)
              << " preview_only=" << (r.previewOnly ? 1 : 0)
              << " provenance_verified=" << (r.provenanceVerified ? 1 : 0)
              << " runtime_applied=" << (r.runtimeApplied ? 1 : 0)
              << " physical_lens_claim=" << (r.physicalLensClaim ? 1 : 0)
              << " k1=" << r.coeffs.k1
              << " k2=" << r.coeffs.k2
              << " min_deriv=" << r.minDerivativeOnDomain
              << " max_res=" << r.maxResidual
              << " cond=" << r.conditionNumber
              << "\n";
}

int RunSynthetic() {
    Scope sc{};
    sc.expectedGeneration = 0x100000009ULL;
    sc.sampleGeneration = 0x100000009ULL;
    sc.expectedEpoch = 0x200000003ULL;
    sc.sampleEpoch = 0x200000003ULL;
    sc.expectedPhoneId = 1001u;
    sc.phoneId = 1001u;
    sc.expectedMountId = 2002u;
    sc.mountId = 2002u;
    sc.sequence = 1u;
    sc.provenance = Provenance::Synthetic;

    const EyeDomain leftDom{528.0, 534.0, 540.0, 1.0};
    const EyeDomain rightDom{1628.0, 546.0, 540.0, 1.0};
    const struct { Eye eye; const EyeDomain* dom; Channel ch; const char* name; RadialCoeffs truth; } cases[] = {
        {Eye::Left, &leftDom, Channel::Red, "left_r", {-0.14, 0.08, 1.0}},
        {Eye::Left, &leftDom, Channel::Green, "left_g", {-0.12, 0.06, 1.0}},
        {Eye::Left, &leftDom, Channel::Blue, "left_b", {-0.10, 0.05, 1.0}},
        {Eye::Right, &rightDom, Channel::Red, "right_r", {-0.14, 0.08, 1.0}},
        {Eye::Right, &rightDom, Channel::Green, "right_g", {-0.12, 0.06, 1.0}},
        {Eye::Right, &rightDom, Channel::Blue, "right_b", {-0.10, 0.05, 1.0}},
    };

    for (const auto& cs : cases) {
        const auto pts = MakeSyntheticPoints(cs.truth, 9u);
        const auto fit = FitRadialChannel(true, cs.eye, cs.ch, sc, *cs.dom, pts);
        if (!fit.valid || !fit.nonIdentityPreview || fit.provenanceVerified || fit.runtimeApplied) return 3;
        PrintFit(cs.name, fit);
    }
    return 0;
}

// Explicit offline input, separately from --synthetic and the default OFF
// path. Local scope is a constant opaque run identity, never a phone or mount
// identity, and does not establish physical measurement provenance.
constexpr std::size_t MaxTotal=67000,MaxLine=512,MaxToken=48;
enum class Read { Line,End,Invalid };
Read ReadLine(std::string& line,std::size_t& total){
    line.clear();
    for(;;){
        const int c=std::cin.get();
        if(c==std::char_traits<char>::eof())return std::cin.eof()&&!std::cin.bad()&&line.empty()?Read::End:Read::Invalid;
        if(++total>MaxTotal)return Read::Invalid;
        if(c=='\n'){
            if(!line.empty()&&line.back()=='\r')line.pop_back();
            return line.empty()?Read::Invalid:Read::Line;
        }
        if(line.size()>=MaxLine+1||(!line.empty()&&line.back()=='\r')||(c!='\r'&&(c<32||c>126)))return Read::Invalid;
        if(c!='\r'&&line.size()>=MaxLine)return Read::Invalid;
        line.push_back(static_cast<char>(c));
    }
}
template<std::size_t N> bool Fields(std::string_view text,std::array<std::string_view,N>& out){
    for(std::size_t i=0;i<N;++i){
        const auto sep=text.find(' ');
        if((i+1==N)!=(sep==std::string_view::npos))return false;
        out[i]=text.substr(0,sep);if(out[i].empty()||out[i].size()>MaxToken)return false;
        if(sep!=std::string_view::npos)text.remove_prefix(sep+1);
    }
    return true;
}
bool FiniteDecimal(std::string_view s,double& out){
    if(s.empty())return false;
    std::size_t i=0,digits=0;bool nonzero=false;
    if(s[i]=='+'||s[i]=='-')++i;
    auto digitsAt=[&](){while(i<s.size()&&s[i]>='0'&&s[i]<='9'){nonzero|=s[i]!='0';++digits;++i;}};
    digitsAt();
    if(i<s.size()&&s[i]=='.'){++i;digitsAt();}
    if(!digits)return false;
    if(i<s.size()&&(s[i]=='e'||s[i]=='E')){
        ++i;if(i<s.size()&&(s[i]=='+'||s[i]=='-'))++i;
        const auto start=i;while(i<s.size()&&s[i]>='0'&&s[i]<='9')++i;
        if(i==start)return false;
    }
    if(i!=s.size())return false;
    if(s.front()=='+')s.remove_prefix(1);
    auto r=std::from_chars(s.data(),s.data()+s.size(),out,std::chars_format::general);
    return r.ec==std::errc{}&&r.ptr==s.data()+s.size()&&std::isfinite(out)&&(!nonzero||out!=0.0);
}
void ManualReport(const char* status,const char* reason,const FitResult* result=nullptr,std::size_t count=0){
    std::cout.imbue(std::locale::classic());
    std::cout<<"{\"status\":\""<<status<<"\",\"reason\":\""<<reason<<"\",\"provenance_verified\":false,\"runtime_applied\":false,\"physical_lens_claim\":false,\"advisory_only\":true";
    if(result){const auto& r=*result;
        std::cout<<std::setprecision(std::numeric_limits<double>::max_digits10)
                 <<",\"eye\":\""<<(r.eye==Eye::Left?"left":"right")<<"\",\"channel\":\""<<(r.channel==Channel::Red?"red":r.channel==Channel::Green?"green":"blue")<<'"'
                 <<",\"count\":"<<count<<",\"max_r\":"<<r.coeffs.maxR<<",\"k1\":"<<r.coeffs.k1<<",\"k2\":"<<r.coeffs.k2<<",\"min_derivative\":"<<r.minDerivativeOnDomain
                 <<",\"condition\":"<<r.conditionNumber<<",\"rms\":"<<r.rmsResidual<<",\"max_residual\":"<<r.maxResidual;
    }
    std::cout<<"}\n";
}
int RunManual(){
#ifdef _WIN32
    if(_setmode(_fileno(stdin),_O_BINARY)==-1)return 2;
#endif
    auto invalid=[](){ManualReport("INVALID_INPUT","invalid_format");return 2;};
    std::size_t total=0;std::string line;std::array<std::string_view,4> scopeLine{};
    if(ReadLine(line,total)!=Read::Line||line!="VRFUSION_LENS_RADIAL_V1"||ReadLine(line,total)!=Read::Line||!Fields(line,scopeLine)||scopeLine[0]!="SCOPE")return invalid();
    Eye eye;Channel channel;double domainMax=0;
    if(scopeLine[1]=="left")eye=Eye::Left;else if(scopeLine[1]=="right")eye=Eye::Right;else return invalid();
    if(scopeLine[2]=="red")channel=Channel::Red;else if(scopeLine[2]=="green")channel=Channel::Green;else if(scopeLine[2]=="blue")channel=Channel::Blue;else return invalid();
    if(!FiniteDecimal(scopeLine[3],domainMax))return invalid();
    std::vector<Correspondence> rows;rows.reserve(kMaxPoints);
    for(;;){
        const auto state=ReadLine(line,total);if(state==Read::End)break;
        std::array<std::string_view,3> f{};Correspondence point{};
        if(state!=Read::Line||rows.size()>=kMaxPoints||!Fields(line,f)||f[0]!="POINT"||!FiniteDecimal(f[1],point.undistortedR)||!FiniteDecimal(f[2],point.distortedR))return invalid();
        rows.push_back(point);
    }
    Scope local{};local.expectedGeneration=local.sampleGeneration=local.expectedEpoch=local.sampleEpoch=1;
    local.expectedPhoneId=local.phoneId=local.expectedMountId=local.mountId=local.sequence=1;
    local.provenance=Provenance::OperatorDeclared;
    // Both radii are already normalized by the operator. Unit normalization
    // and origin here are mathematical placeholders, not optical measurements.
    const EyeDomain domain{0.,0.,1.,domainMax};
    const auto fit=FitRadialChannel(true,eye,channel,local,domain,rows);
    if(!fit.valid){ManualReport("FIT_REFUSED",RejectReasonName(fit.reason));return 1;}
    ManualReport("ACCEPTED","none",&fit,rows.size());return 0;
}

} // namespace

int main(int argc, char** argv) {
    if (argc == 1) {
        FitResult off{};
        PrintFit("default_off", off);
        return 0;
    }
    if (argc == 2 && std::strcmp(argv[1], "--synthetic") == 0) {
        return RunSynthetic();
    }
    if(argc==2&&std::strcmp(argv[1],"--independent-normalized-radii")==0)return RunManual();
    std::cerr << "unsupported_args\n";
    return 2;
}
