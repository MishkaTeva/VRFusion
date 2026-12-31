#include "h2_preview_pipe.h"
#include <cassert>
#include <iostream>
using namespace vrfusion_native::h2;
int main(){
    const std::string path="0043003a005c006100640062002e006500780065"; // synthetic C:\adb.exe
    const std::string good="H2_ROUTE_V1 1 17 Demo_A-1 usb:1-4.2 "+path;
    auto route=ParsePreviewRoute(good);assert(route&&route->selection==1&&route->transport==17&&route->serial=="Demo_A-1"&&route->usb=="usb:1-4.2"&&route->adb==L"C:\\adb.exe");
    for(const auto& bad:std::vector<std::string>{"",good+" extra",good+"\n","H2_ROUTE_V1 01 17 Demo_A-1 usb:1-4.2 "+path,"H2_ROUTE_V1 1 0 Demo_A-1 usb:1-4.2 "+path,"H2_ROUTE_V1 1 17 -d usb:1-4.2 "+path,"H2_ROUTE_V1 1 17 Demo_A-1 usb:1-.4 "+path,"H2_ROUTE_V1 1 17 Demo_A-1 tcp:1 "+path,"H2_ROUTE_V1 1 17 Demo_A-1 usb:1-4.2 0000","H2_ROUTE_V1 1 17 Demo_A-1 usb:1-4.2 ABCD"})assert(!ParsePreviewRoute(bad));
    std::cout<<"H2 preview private route parsing PASS\n";
}
