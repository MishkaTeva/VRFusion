#include "h2_preview_pipe.h"
#include <cassert>
#include <iostream>
#include <stdexcept>
using namespace vrfusion_native::h2;
#ifdef _WIN32
namespace {
using namespace std::chrono_literals;
struct TestClock {
    static inline std::chrono::milliseconds elapsed{};
    static auto now(){return elapsed;}
};
struct Pipe {
    HANDLE reader=nullptr,writer=nullptr;
    explicit Pipe(std::string_view input){
        if(!CreatePipe(&reader,&writer,nullptr,0))throw std::runtime_error("test pipe");
        DWORD written=0;
        if(!WriteFile(writer,input.data(),static_cast<DWORD>(input.size()),&written,nullptr)||written!=input.size())
            throw std::runtime_error("test pipe input");
    }
    PreviewPipe borrow()const{
        // Only this standalone test process borrows the synthetic stdin.
        const auto saved=GetStdHandle(STD_INPUT_HANDLE);
        if(!SetStdHandle(STD_INPUT_HANDLE,reader))throw std::runtime_error("test stdin");
        PreviewPipe pipe;
        if(!SetStdHandle(STD_INPUT_HANDLE,saved))throw std::runtime_error("restore stdin");
        return pipe;
    }
    DWORD available()const{
        DWORD bytes=0;
        if(!PeekNamedPipe(reader,nullptr,0,nullptr,&bytes,nullptr))throw std::runtime_error("test pipe state");
        return bytes;
    }
    void disconnect(){CloseHandle(writer);writer=nullptr;}
    ~Pipe(){if(writer)CloseHandle(writer);CloseHandle(reader);}
};
enum class Edge { Before, AtLF, AfterLF, Cancel, Disconnect };
bool publication(Edge edge){
    Pipe handles("H2_OPEN\r\n");
    auto pipe=handles.borrow();
    TestClock::elapsed=0ms;
    const auto result=pipe.Line<TestClock>(10ms,[&]{
        const DWORD left=handles.available();
        if(left==1)TestClock::elapsed=edge==Edge::AtLF?10ms:9ms;
        if(left==0){
            if(edge==Edge::AfterLF)TestClock::elapsed=10ms;
            if(edge==Edge::Cancel)return false;
            if(edge==Edge::Disconnect)handles.disconnect();
        }
        return true;
    });
    if(edge==Edge::Before)return result&&*result=="H2_OPEN";
    if(edge==Edge::AtLF&&handles.available()!=1)return false;
    return !result;
}
bool pipe_boundaries(){
    bool ok=true;
    for(auto edge:{Edge::Before,Edge::AtLF,Edge::AfterLF,Edge::Cancel,Edge::Disconnect}){
        if(!publication(edge)){
            std::cerr<<"unexpected pipe admission at edge "<<static_cast<int>(edge)<<"\n";
            ok=false;
        }
    }
    Pipe handles("H2_PAIR\nH2_OPEN\r\n");
    auto pipe=handles.borrow();
    const auto current=[] {return true;};
    return !pipe.Line(0ms,current)&&pipe.Line(1s,current)=="H2_PAIR"&&
           pipe.Line(1s,current)=="H2_OPEN"&&ok;
}
}
#endif
int main(){
#ifdef _WIN32
    if(!pipe_boundaries())return 1;
#endif
    const std::string path="0043003a005c006100640062002e006500780065"; // synthetic C:\adb.exe
    const std::string good="H2_ROUTE_V1 1 17 Demo_A-1 usb:1-4.2 "+path;
    auto route=ParsePreviewRoute(good);assert(route&&route->selection==1&&route->transport==17&&route->serial=="Demo_A-1"&&route->usb=="usb:1-4.2"&&route->adb==L"C:\\adb.exe");
    for(const auto& bad:std::vector<std::string>{"",good+" extra",good+"\n","H2_ROUTE_V1 01 17 Demo_A-1 usb:1-4.2 "+path,"H2_ROUTE_V1 1 0 Demo_A-1 usb:1-4.2 "+path,"H2_ROUTE_V1 1 17 -d usb:1-4.2 "+path,"H2_ROUTE_V1 1 17 Demo_A-1 usb:1-.4 "+path,"H2_ROUTE_V1 1 17 Demo_A-1 tcp:1 "+path,"H2_ROUTE_V1 1 17 Demo_A-1 usb:1-4.2 0000","H2_ROUTE_V1 1 17 Demo_A-1 usb:1-4.2 ABCD"})assert(!ParsePreviewRoute(bad));
    std::cout<<"H2 preview private route parsing PASS\n";
}
