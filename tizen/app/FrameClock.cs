using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Threading;
using Tizen.NUI;

namespace NativeScript
{
    /// <summary>
    /// Ticks on the UI thread once per frame of the display while it runs. A timer drifts against the
    /// display, so that now and then two ticks fall in one frame and none in another.
    /// </summary>
    internal sealed class FrameClock : FrameUpdateCallbackInterface
    {
        private readonly Action _tick;
        private bool _running;
        private int _waiting;
        private double _time;

        /// <param name="onFrame">Receives the frame's time in milliseconds of the monotonic clock.</param>
        internal FrameClock(Action<double> onFrame) : base(1)
        {
            _tick = () =>
            {
                Volatile.Write(ref _waiting, 0);
                if (_running) onFrame(Volatile.Read(ref _time));
            };
        }

        internal bool Running
        {
            set
            {
                if (_running == value) return;
                _running = value;
                if (value) Window.Instance.AddFrameUpdateCallback(this);
                else Window.Instance.RemoveFrameUpdateCallback(this);
            }
        }

        // on NUI's update thread; true keeps the frames coming when nothing changes on screen
        public override bool OnUpdate(FrameUpdateCallbackInterface clock, float elapsed)
        {
            Volatile.Write(ref _time, Stopwatch.GetTimestamp() * 1000.0 / Stopwatch.Frequency);
            // a busy UI thread skips frames instead of falling behind
            if (Interlocked.Exchange(ref _waiting, 1) == 0) UIThread.Post(_tick);
            return true;
        }

        /// <summary>
        /// Runs an action on the UI thread once the render thread has finished every frame that
        /// was made before this call.
        /// </summary>
        internal static void AfterFrame(Action action)
        {
            var barrier = new Barrier(action);
            s_barriers.Add(barrier);
            Window.Instance.AddFrameUpdateCallback(barrier);
        }

        // NUI keeps only native pointers to these
        private static readonly HashSet<Barrier> s_barriers = new HashSet<Barrier>();

        private sealed class Barrier : FrameUpdateCallbackInterface
        {
            private readonly Action _done;
            private int _updates;

            internal Barrier(Action action) : base(1)
            {
                _done = () =>
                {
                    Window.Instance.RemoveFrameUpdateCallback(this);
                    s_barriers.Remove(this);
                    action();
                };
            }

            // NUI takes this callback in order with the changes made before it, so the first update has
            // those, and the second one comes after the frame of the first was rendered
            public override bool OnUpdate(FrameUpdateCallbackInterface clock, float elapsed)
            {
                if (++_updates == 2) UIThread.Post(_done);
                return _updates < 2;
            }
        }
    }
}
