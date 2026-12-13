using System;using System.ComponentModel;using System.Runtime.InteropServices;using System.Text;
public static class TunaKvmIddInstall {
 [StructLayout(LayoutKind.Sequential)] struct Info { public int size;public Guid cls;public uint dev;public IntPtr reserved; }
 [DllImport("setupapi.dll",SetLastError=true)] static extern IntPtr SetupDiCreateDeviceInfoList(ref Guid c,IntPtr p);
 [DllImport("setupapi.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern bool SetupDiCreateDeviceInfoW(IntPtr s,string name,ref Guid c,string desc,IntPtr p,uint flags,ref Info i);
 [DllImport("setupapi.dll",SetLastError=true)] static extern bool SetupDiSetDeviceRegistryPropertyW(IntPtr s,ref Info i,uint prop,byte[] data,int n);
 [DllImport("setupapi.dll",SetLastError=true)] static extern bool SetupDiCallClassInstaller(uint f,IntPtr s,ref Info i);
 [DllImport("setupapi.dll")] static extern bool SetupDiDestroyDeviceInfoList(IntPtr s);
 [DllImport("newdev.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern bool UpdateDriverForPlugAndPlayDevicesW(IntPtr p,string id,string inf,uint flags,out bool reboot);
 [StructLayout(LayoutKind.Sequential,CharSet=CharSet.Unicode)] public struct Display {
  public int size;[MarshalAs(UnmanagedType.ByValTStr,SizeConst=32)]public string name;[MarshalAs(UnmanagedType.ByValTStr,SizeConst=128)]public string desc;public uint flags;[MarshalAs(UnmanagedType.ByValTStr,SizeConst=128)]public string id;[MarshalAs(UnmanagedType.ByValTStr,SizeConst=128)]public string key;
 }
 [StructLayout(LayoutKind.Explicit,Size=220)] struct Mode {[FieldOffset(68)]public ushort size;[FieldOffset(72)]public uint fields;[FieldOffset(76)]public int x;[FieldOffset(80)]public int y;[FieldOffset(172)]public uint width;[FieldOffset(176)]public uint height;}
 [DllImport("user32.dll",CharSet=CharSet.Unicode)]static extern bool EnumDisplayDevicesW(string n,uint i,ref Display d,uint flags);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)]static extern int ChangeDisplaySettingsExW(string n,ref Mode m,IntPtr p,uint f,IntPtr l);
 public static void Install(string inf){
  Guid cls=new Guid("4d36e968-e325-11ce-bfc1-08002be10318");IntPtr set=SetupDiCreateDeviceInfoList(ref cls,IntPtr.Zero);if(set==new IntPtr(-1))throw new Win32Exception();
  Info i=new Info();i.size=Marshal.SizeOf(i);bool registered=false;
  try{
   if(!SetupDiCreateDeviceInfoW(set,"Display",ref cls,"TunaKVM Virtual Display Driver",IntPtr.Zero,1,ref i))throw new Win32Exception();
   byte[] id=Encoding.Unicode.GetBytes("Root\\MttVDD\0\0");
   if(!SetupDiSetDeviceRegistryPropertyW(set,ref i,1,id,id.Length))throw new Win32Exception();
   if(!SetupDiCallClassInstaller(0x19,set,ref i))throw new Win32Exception();registered=true;
   bool reboot;if(!UpdateDriverForPlugAndPlayDevicesW(IntPtr.Zero,"Root\\MttVDD",inf,1,out reboot))throw new Win32Exception();
   if(reboot)throw new Exception("Driver installation requires reboot; takeover not ready.");
  }catch{if(registered)SetupDiCallClassInstaller(5,set,ref i);throw;}finally{SetupDiDestroyDeviceInfoList(set);}
 }
 public static Display[] Outputs() {
  var devices = new System.Collections.Generic.List<Display>();
  for (uint j=0; j<64; j++) {
   Display d = new Display();
   d.size = Marshal.SizeOf(d);
   if (!EnumDisplayDevicesW(null, j, ref d, 0)) break;
   if (d.desc == "Virtual Display Driver") devices.Add(d);
  }
  return devices.ToArray();
 }
 // Only called immediately after a fresh installation on an empty adapter set.
 public static bool DetachNewOutput() {
  var outputs = Outputs();
  if (outputs.Length != 1) return false;
  Display d = outputs[0];
  if ((d.flags & 4) != 0) throw new Exception("Refusing to detach the primary display.");
  if ((d.flags & 1) != 0) {
   Mode m = new Mode();
   m.size = 220;
   m.fields = 0x180020;
   int r = ChangeDisplaySettingsExW(d.name, ref m, IntPtr.Zero, 1, IntPtr.Zero);
   if (r != 0) throw new Exception("Detach failed: " + r);
  }
  foreach (Display check in Outputs()) {
   if (check.name == d.name && check.key == d.key && (check.flags & 1) == 0) return true;
  }
  return false;
 }
}
