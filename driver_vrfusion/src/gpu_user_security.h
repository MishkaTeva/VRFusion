#pragma once
#include <windows.h>
#include <aclapi.h>
#include <vector>
#pragma comment(lib,"advapi32.lib")
namespace vrfusion_gpu_stream {
class UserSecurity {
    SECURITY_DESCRIPTOR sd{};
    PACL acl=nullptr;
    std::vector<unsigned char> tokenData;
public:
    SECURITY_ATTRIBUTES sa{};
    ~UserSecurity(){if(acl)LocalFree(acl);}
    bool Init(){
        HANDLE token=nullptr; DWORD bytes=0;
        if(!OpenProcessToken(GetCurrentProcess(),TOKEN_QUERY,&token))return false;
        GetTokenInformation(token,TokenUser,nullptr,0,&bytes);
        tokenData.resize(bytes);
        BOOL ok=bytes && GetTokenInformation(token,TokenUser,tokenData.data(),bytes,&bytes);
        CloseHandle(token);
        if(!ok)return false;
        auto tu=reinterpret_cast<TOKEN_USER*>(tokenData.data());
        EXPLICIT_ACCESSW ea{}; ea.grfAccessPermissions=GENERIC_ALL;
        ea.grfAccessMode=SET_ACCESS; ea.grfInheritance=NO_INHERITANCE;
        ea.Trustee.TrusteeForm=TRUSTEE_IS_SID; ea.Trustee.TrusteeType=TRUSTEE_IS_USER;
        ea.Trustee.ptstrName=reinterpret_cast<LPWSTR>(tu->User.Sid);
        if(SetEntriesInAclW(1,&ea,nullptr,&acl)!=ERROR_SUCCESS ||
           !InitializeSecurityDescriptor(&sd,SECURITY_DESCRIPTOR_REVISION) ||
           !SetSecurityDescriptorDacl(&sd,TRUE,acl,FALSE))return false;
        sa.nLength=sizeof(sa);sa.lpSecurityDescriptor=&sd;sa.bInheritHandle=FALSE;
        return true;
    }
};
}
