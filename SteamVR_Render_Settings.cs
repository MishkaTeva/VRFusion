using System;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

// Valve openvr_capi.h: IVRSystem_026 and IVRSettings_003 FnTable ABI.
// Background initialization fails if SteamVR is not running. This helper
// never starts/stops the runtime or alters a headset's transport dimensions.
public sealed class VrfusionRenderSettings : IDisposable {
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    static extern IntPtr LoadLibraryEx(string path, IntPtr reserved, uint flags);
    [DllImport("kernel32.dll", CharSet=CharSet.Ansi, ExactSpelling=true)]
    static extern IntPtr GetProcAddress(IntPtr module, string name);
    [DllImport("kernel32.dll")] static extern bool FreeLibrary(IntPtr module);

    [UnmanagedFunctionPointer(CallingConvention.Cdecl)] delegate uint Init(ref int error, int type);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)] delegate void Shutdown();
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)] delegate IntPtr Interface(string name, ref int error);
    [UnmanagedFunctionPointer(CallingConvention.StdCall)] delegate uint StringProperty(uint device,int prop,[Out] StringBuilder buffer,uint length,ref int error);
    [UnmanagedFunctionPointer(CallingConvention.StdCall)] delegate void Recommended(ref uint width,ref uint height);
    [UnmanagedFunctionPointer(CallingConvention.StdCall)] delegate int GetInt(string section,string key,ref int error);
    [UnmanagedFunctionPointer(CallingConvention.StdCall)] delegate void SetInt(string section,string key,int value,ref int error);
    [UnmanagedFunctionPointer(CallingConvention.StdCall)] delegate void Remove(string section,string key,ref int error);
    IntPtr module; bool initialized; Shutdown shutdown; int disposed;
    StringProperty property; Recommended recommended; GetInt getInt; SetInt setInt; Remove remove;
    const string Section = "steamvr", Key = "maxRecommendedResolution";
    static T Delegate<T>(IntPtr p) where T:class {
        if(p==IntPtr.Zero) throw new InvalidOperationException("OpenVR function unavailable");
        return Marshal.GetDelegateForFunctionPointer(p,typeof(T)) as T;
    }
    T Export<T>(string name) where T:class { return Delegate<T>(GetProcAddress(module,name)); }
    static T Slot<T>(IntPtr table,int index) where T:class {
        if(table==IntPtr.Zero) throw new InvalidOperationException("OpenVR interface unavailable");
        return Delegate<T>(Marshal.ReadIntPtr(table,index*IntPtr.Size));
    }
    public VrfusionRenderSettings(string dll) {
        try {
            module=LoadLibraryEx(dll,IntPtr.Zero,0x100|0x800);
            if(module==IntPtr.Zero) throw new InvalidOperationException("Cannot load registered OpenVR client");
            var init=Export<Init>("VR_InitInternal");
            shutdown=Export<Shutdown>("VR_ShutdownInternal");
            var iface=Export<Interface>("VR_GetGenericInterface");
            int error=0; init(ref error,3);
            if(error!=0) throw new InvalidOperationException("OpenVR background init failed: "+error);
            initialized=true;
            var system=iface("FnTable:IVRSystem_026",ref error);
            if(error!=0) throw new InvalidOperationException("OpenVR system unavailable: "+error);
            var settings=iface("FnTable:IVRSettings_003",ref error);
            if(error!=0) throw new InvalidOperationException("OpenVR settings unavailable: "+error);
            recommended=Slot<Recommended>(system,0);
            property=Slot<StringProperty>(system,28);
            getInt=Slot<GetInt>(settings,6); setInt=Slot<SetInt>(settings,2); remove=Slot<Remove>(settings,10);
        } catch { Dispose(); throw; }
    }
    string Property(int prop) {
        var b=new StringBuilder(256); int error=0;
        uint n=property(0,prop,b,256,ref error);
        return error==0 && n>0 && n<=256 ? b.ToString() : "";
    }
    public bool IsVrfusionHmd() {
        return Property(1002)=="vrfusion_hmd" && Property(1001)=="VRFusion HMD" && Property(1005)=="VRFusion";
    }
    public uint[] GetRecommendedSize() { uint w=0,h=0; recommended(ref w,ref h); return new uint[]{w,h}; }
    public int GetCap() { int e=0,v=getInt(Section,Key,ref e); if(e!=0) throw new InvalidOperationException("OpenVR read cap failed: "+e); return v; }
    public void SetCap(int value) { int e=0; setInt(Section,Key,value,ref e); if(e!=0) throw new InvalidOperationException("OpenVR set cap failed: "+e); }
    public void RemoveCap() { int e=0; remove(Section,Key,ref e); if(e!=0) throw new InvalidOperationException("OpenVR remove cap failed: "+e); }
    ~VrfusionRenderSettings() {
        Dispose(false);
    }
    void Dispose(bool disposing) {
        if(Interlocked.Exchange(ref disposed,1)!=0) return;
        if(initialized) { initialized=false; try { shutdown(); } catch {} }
        if(module!=IntPtr.Zero) {
            IntPtr loaded=module;
            module=IntPtr.Zero;
            try { FreeLibrary(loaded); } catch {}
        }
    }
    public void Dispose() {
        Dispose(true);
        GC.SuppressFinalize(this);
    }
}
