using System;
using System.Runtime.InteropServices;
using System.Threading;
using Tizen.NUI;
using Tizen.NUI.BaseComponents;

namespace NativeScript
{
    /// <summary>
    /// A view that native code, such as a Node-API addon, draws with OpenGL ES 3. NUI calls it on the
    /// render thread, which can't run JavaScript. Addresses are numbers, as JavaScript makes the view.
    /// </summary>
    public unsafe class NativeGLView : DirectRenderingGLView
    {
        private const int IdleFrames = 30;
        private readonly object _lock = new object();
        private readonly delegate* unmanaged[Cdecl]<IntPtr, float*, float, float, int*, int> _render;
        private readonly delegate* unmanaged[Cdecl]<IntPtr, void> _release;
        private IntPtr _data;
        private GCHandle _handle;
        private readonly Action _rest;
        private int _idleFrames;
        // NUI keeps only native pointers to these
        private readonly GLInitializeDelegate _onInitialize;
        private readonly GLRenderFrameDelegate _onRender;
        private readonly GLTerminateDelegate _onTerminate;

        /// <param name="render">
        /// int (void *data, const float matrix[16], float width, float height, const int clip[4]):
        /// draws the frame, and returns 1 when another one waits. The matrix takes positions
        /// from the view's center, y down, to clip space. The clip is the rectangle for glScissor.
        /// </param>
        /// <param name="release">void (void *data): called once, when nothing draws anymore</param>
        public NativeGLView(double render, double release, double data) : base(ColorFormat.RGBA8888, BackendMode.DirectRendering)
        {
            _render = (delegate* unmanaged[Cdecl]<IntPtr, float*, float, float, int*, int>)ToAddress(render);
            _release = (delegate* unmanaged[Cdecl]<IntPtr, void>)ToAddress(release);
            _data = ToAddress(data);
            _handle = GCHandle.Alloc(this);
            _rest = () =>
            {
                if (_handle.IsAllocated && Volatile.Read(ref _idleFrames) >= IdleFrames) RenderingMode = GLRenderingMode.OnDemand;
            };
            _onInitialize = () => { };
            _onRender = Render;
            _onTerminate = () => { };
            SetGraphicsConfig(false, false, 0, GLESVersion.Version30);
            RegisterGLCallbacks(_onInitialize, _onRender, _onTerminate);
            RenderingMode = GLRenderingMode.OnDemand;
        }

        // unsigned, as half of a 32-bit process's addresses would be negative otherwise
        private static IntPtr ToAddress(double number) => (nint)(nuint)number;

        /// <summary>The address of void (void *view), which draws a new frame. For the UI thread.</summary>
        public static double RequestRender => (nuint)(delegate* unmanaged[Cdecl]<IntPtr, void>)&Request;

        /// <summary>What RequestRender takes.</summary>
        public double Address => _handle.IsAllocated ? (nuint)(nint)GCHandle.ToIntPtr(_handle) : 0;

        [UnmanagedCallersOnly(CallConvs = new[] { typeof(System.Runtime.CompilerServices.CallConvCdecl) })]
        private static void Request(IntPtr view) => (GCHandle.FromIntPtr(view).Target as NativeGLView)?.Draw();

        // Requests come from the UI thread, which an animation keeps too busy to make one for every
        // frame of the display in time. So the view draws by itself until nothing new came for a while.
        private void Draw()
        {
            Volatile.Write(ref _idleFrames, 0);
            if (RenderingMode != GLRenderingMode.Continuous) RenderingMode = GLRenderingMode.Continuous;
        }

        private int Render(in RenderCallbackInput input)
        {
            lock (_lock)
            {
                if (_data == IntPtr.Zero) return 0;
                var matrix = stackalloc float[16];
                for (var i = 0u; i < 16; i++) matrix[i] = input.Mvp.ValueOfIndex(i);
                var box = input.ClippingBox;
                var clip = stackalloc[] { box.X, box.Y, box.Width, box.Height };
                var state = GLState.Save();
                var waits = _render(_data, matrix, input.Size.Width, input.Size.Height, clip) != 0;
                state.Restore();
                if (waits) Volatile.Write(ref _idleFrames, 0);
                else if (Interlocked.Increment(ref _idleFrames) == IdleFrames) UIThread.Post(_rest);
                return 1;
            }
        }

        protected override void Dispose(DisposeTypes type)
        {
            if (!_handle.IsAllocated) return;
            _handle.Free();
            Unparent();
            // the render thread may still be in a frame that shows the view, and NUI doesn't wait for it
            FrameClock.AfterFrame(() =>
            {
                base.Dispose(type);
                lock (_lock)
                {
                    _release(_data);
                    _data = IntPtr.Zero;
                }
            });
        }
    }
}
