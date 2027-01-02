using System;
using System.Collections.Concurrent;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace NativeScript
{
    /// <summary>Runs code on the UI thread, whose loop is GLib's.</summary>
    internal static unsafe class UIThread
    {
        /// <summary>GLib's default priority, which NUI's own events have. Idle callbacks would wait for those.</summary>
        private const int Priority = 0;

        [DllImport("libglib-2.0.so.0")]
        private static extern uint g_idle_add_full(int priority, delegate* unmanaged[Cdecl]<IntPtr, int> callback, IntPtr data, IntPtr notify);

        private static readonly ConcurrentQueue<Action> s_actions = new ConcurrentQueue<Action>();

        /// <summary>From any thread.</summary>
        internal static void Post(Action action)
        {
            s_actions.Enqueue(action);
            g_idle_add_full(Priority, &Run, IntPtr.Zero, IntPtr.Zero);
        }

        [UnmanagedCallersOnly(CallConvs = new[] { typeof(CallConvCdecl) })]
        private static int Run(IntPtr data)
        {
            if (s_actions.TryDequeue(out var action)) action();
            return 0;
        }
    }
}
