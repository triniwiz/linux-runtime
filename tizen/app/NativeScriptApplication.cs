using System;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Threading;
using Tizen.Applications;
using Tizen.NUI;
using Path = System.IO.Path;

namespace NativeScript
{
    /// <summary>Runs the JavaScript app in res/app on the UI thread.</summary>
    public class NativeScriptApplication : NUIApplication
    {
        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate void Print(IntPtr text, int length, int isError);

        [DllImport("nativescript")]
        private static extern int ns_start(IntPtr bridge, IntPtr widgets, string metadata, string app, string data, string cache, Print print);

        [DllImport("nativescript")]
        private static extern void ns_low_memory();

        [DllImport("libc.so.6")]
        private static extern int setenv(string name, string value, int overwrite);

        // keeps the delegate alive, because native code calls it
        private static Print s_print;

        protected virtual void Log(string line, bool isError)
        {
            if (isError) Tizen.Log.Error("NativeScript", line);
            else Tizen.Log.Info("NativeScript", line);
        }

        protected override void OnLowMemory(LowMemoryEventArgs e)
        {
            if (e.LowMemoryStatus == LowMemoryStatus.SoftWarning || e.LowMemoryStatus == LowMemoryStatus.HardWarning) ns_low_memory();
            base.OnLowMemory(e);
        }

        protected override void OnCreate()
        {
            base.OnCreate();
            var directories = Tizen.Applications.Application.Current.DirectoryInfo;
            var res = directories.Resource;
            var icu = Path.GetFullPath(Path.Combine(res, "../lib/libnativescript_icu.so"));
            // Environment.SetEnvironmentVariable would only change .NET's copy, which native code doesn't see
            if (File.Exists(icu)) setenv("NS_ICU_LIBRARY", icu, 1);

            s_print = (text, length, isError) => Log(Marshal.PtrToStringUTF8(text, length), isError != 0);

            var bridge = Assembly.Load("DotNetBridge").GetType("NativeScriptBridge.Bridge", true);
            bridge.GetMethod("SetUIContext").Invoke(null, new object[] { SynchronizationContext.Current });
            var entryPoints = bridge.GetMethod("GetEntryPoints").Invoke(null, null);
            var memory = Marshal.AllocHGlobal(Marshal.SizeOf(entryPoints));
            try
            {
                Marshal.StructureToPtr(entryPoints, memory, false);
                ns_start(memory, Widgets.Entry, Path.Combine(res, "metadata.bin"), Path.Combine(res, "app"), directories.Data, directories.Cache, s_print);
            }
            finally
            {
                Marshal.FreeHGlobal(memory);
            }
        }
    }
}
