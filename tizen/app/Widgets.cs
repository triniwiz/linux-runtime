using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using Tizen.NUI;
using Tizen.NUI.BaseComponents;
using NUIApplicationBase = Tizen.Applications.Application;

namespace NativeScript
{
    /// <summary>
    /// Creates and changes NUI views for @nativescript/core without the .NET bridge, whose overhead is
    /// larger than most of these operations. Views are identified by numbers. Op and EventKind must
    /// match the values in core's utils/nui.tizen.ts.
    /// </summary>
    public static unsafe class Widgets
    {
        private enum Op
        {
            Create = 1, Dispose, Insert, Remove, Raise, Frame, Position, Background, Border, Radius, Gradient, Shadow,
            Visible, Opacity, Transform, Sensitive, Clip, Rtl, Name, Focusable, Focus, FocusChildren, Listen, Animate,
            Text = 40, TextColor, Font, Align, Lines, Padding, LetterSpacing, LineHeight, Decoration, TextShadow, Measure,
            Image = 60, Fitting, Tint, ImageSize,
            Hint = 70, InputType, Secure, MaxLength, Editable, Select, InputText, Edit,
            WindowStart = 90, WindowSize, WindowColor, AddRoot, RemoveRoot, Dpi, Exit, Frames,
        }

        private enum Kind { View, Label, Image, Field, Editor }

        private enum EventKind { Focus = 1, Blur, Touch, Text, Return, Ready, Finished, Key, Resized, Visibility, Keyboard, Tick }

        [DllImport("nativescript")]
        private static extern int ns_nui_event(int id, int kind, double a, double b, double c, byte* text, int length);

        private static readonly List<View> s_views = new List<View> { null };
        private static readonly Stack<int> s_free = new Stack<int>();
        private static readonly Dictionary<int, PropertyMap> s_fontStyles = new Dictionary<int, PropertyMap>();
        private static readonly Dictionary<int, (float size, int key, string family)> s_fonts = new Dictionary<int, (float, int, string)>();
        private static FrameClock s_frames;
        private static readonly Dictionary<int, Animation> s_animations = new Dictionary<int, Animation>();

        internal static IntPtr Entry => (IntPtr)(delegate* unmanaged[Cdecl]<int, int, double*, int, byte*, int, IntPtr>)&Call;

        /// <summary>Returns the NUI view with this number, for code that uses NUI directly.</summary>
        public static View Get(int id) => s_views[id];

        /// <summary>Registers a view that was created elsewhere and returns its number.</summary>
        public static int Adopt(View view)
        {
            if (s_free.TryPop(out var id)) s_views[id] = view;
            else { id = s_views.Count; s_views.Add(view); }
            return id;
        }

        /// <returns>null, or the error's text, which the caller frees.</returns>
        [UnmanagedCallersOnly(CallConvs = new[] { typeof(System.Runtime.CompilerServices.CallConvCdecl) })]
        private static IntPtr Call(int op, int id, double* n, int count, byte* text, int length)
        {
            try
            {
                n[0] = Run((Op)op, id, n, count, text == null ? "" : System.Text.Encoding.UTF8.GetString(text, length));
                return IntPtr.Zero;
            }
            catch (Exception e)
            {
                return Marshal.StringToCoTaskMemUTF8($"{(Op)op}: {e.Message}");
            }
        }

        private static double Run(Op op, int id, double* n, int count, string text)
        {
            var view = s_views[id];
            switch (op)
            {
                case Op.Create: return Adopt(New((Kind)n[0]));
                case Op.Dispose:
                    StopAnimation(id);
                    s_fonts.Remove(id);
                    s_views[id] = null;
                    s_free.Push(id);
                    view.Dispose();
                    break;
                case Op.Insert: view.Add(s_views[(int)n[0]]); break;
                case Op.Remove: view.Remove(s_views[(int)n[0]]); break;
                case Op.Raise: view.RaiseToTop(); break;
                case Op.Frame:
                    view.Position = new Position((float)n[0], (float)n[1]);
                    view.Size = new Size((float)n[2], (float)n[3]);
                    break;
                case Op.Position: view.Position = new Position((float)n[0], (float)n[1]); break;
                case Op.Background: view.BackgroundColor = ToColor(n[0]); break;
                case Op.Border:
                    view.BorderlineWidth = (float)n[0];
                    // inside the view, as in CSS
                    view.BorderlineOffset = -1;
                    view.BorderlineColor = ToColor(n[1]);
                    break;
                case Op.Radius: view.CornerRadius = new Vector4((float)n[0], (float)n[1], (float)n[2], (float)n[3]); break;
                case Op.Gradient: SetGradient(view, n, count); break;
                case Op.Shadow: view.BoxShadow = count < 4 ? null : new Shadow((float)n[2], ToColor(n[3]), new Vector2((float)n[0], (float)n[1])); break;
                case Op.Visible: if (n[0] != 0) view.Show(); else view.Hide(); break;
                case Op.Opacity: view.Opacity = (float)n[0]; break;
                case Op.Transform:
                    view.Scale = new Vector3((float)n[0], (float)n[1], 1);
                    view.PivotPoint = new Position((float)n[5], (float)n[6], 0.5f);
                    view.Orientation = Turn(n[2], Vector3.ZAxis) * Turn(n[4], Vector3.YAxis) * Turn(n[3], Vector3.XAxis);
                    break;
                case Op.Sensitive: view.Sensitive = n[0] != 0; break;
                case Op.Clip: view.ClippingMode = n[0] != 0 ? ClippingModeType.ClipToBoundingBox : ClippingModeType.Disabled; break;
                case Op.Rtl: view.LayoutDirection = n[0] != 0 ? ViewLayoutDirectionType.RTL : ViewLayoutDirectionType.LTR; break;
                case Op.Name: view.Name = text; break;
                case Op.Focusable: view.Focusable = n[0] != 0; break;
                case Op.Focus:
                    if (view == null) FocusManager.Instance.ClearFocus();
                    else return FocusManager.Instance.SetCurrentFocusView(view) ? 1 : 0;
                    break;
                case Op.FocusChildren: view.FocusableChildren = n[0] != 0; break;
                case Op.Listen: Listen(id, view, (EventKind)n[0]); break;
                case Op.Animate: Animate(id, view, n, text); break;

                case Op.Text:
                    ((TextLabel)view).EnableMarkup = n[0] != 0;
                    ((TextLabel)view).Text = text;
                    break;
                case Op.TextColor:
                    if (view is TextLabel colored) colored.TextColor = ToColor(n[0]);
                    else if (view is TextField field) field.PrimaryCursorColor = field.TextColor = ToColor(n[0]);
                    else if (view is TextEditor editor) editor.PrimaryCursorColor = editor.TextColor = ToColor(n[0]);
                    break;
                case Op.Font: SetFont(id, view, (float)n[0], (int)n[1], n[2] != 0, text); break;
                case Op.Align:
                    var horizontal = (HorizontalAlignment)(int)n[0];
                    if (view is TextLabel aligned)
                    {
                        aligned.HorizontalAlignment = horizontal;
                        aligned.VerticalAlignment = (VerticalAlignment)(int)n[1];
                    }
                    else if (view is TextField alignedField) alignedField.HorizontalAlignment = horizontal;
                    else if (view is TextEditor alignedEditor) alignedEditor.HorizontalAlignment = horizontal;
                    break;
                case Op.Lines:
                    ((TextLabel)view).MultiLine = n[0] != 0;
                    ((TextLabel)view).Ellipsis = n[1] != 0;
                    break;
                case Op.Padding: view.Padding = new Extents((ushort)n[0], (ushort)n[2], (ushort)n[1], (ushort)n[3]); break;
                case Op.LetterSpacing: if (view is TextLabel spaced) spaced.CharacterSpacing = (float)n[0]; break;
                case Op.LineHeight: if (view is TextLabel lined) lined.MinLineSize = (float)n[0]; break;
                case Op.Decoration:
                    if (view is not TextLabel decorated) break;
                    decorated.SetUnderline(new Tizen.NUI.Text.Underline { Enable = n[0] != 0 });
                    decorated.SetStrikethrough(new Tizen.NUI.Text.Strikethrough { Enable = n[1] != 0 });
                    break;
                case Op.TextShadow:
                    (view as TextLabel)?.SetShadow(new Tizen.NUI.Text.Shadow { Offset = new Vector2((float)n[0], (float)n[1]), BlurRadius = (float)n[2], Color = ToColor(n[3]) });
                    break;
                case Op.Measure: return Measure(view, (float)n[0]);

                case Op.Image: ((ImageView)view).ResourceUrl = text; break;
                case Op.Fitting: ((ImageView)view).FittingMode = (FittingModeType)(int)n[0]; break;
                case Op.Tint: ((ImageView)view).ImageColor = ToColor(n[0]); break;
                case Op.ImageSize:
                    using (var size = ImageLoader.GetOriginalImageSize(text, true)) return Pack(size.Width, size.Height);

                case Op.Hint:
                    if (view is TextField hinted) { hinted.PlaceholderText = hinted.PlaceholderTextFocused = text; using (var c = ToColor(n[0])) hinted.PlaceholderTextColor = new Vector4(c.R, c.G, c.B, c.A); }
                    else if (view is TextEditor hintedEditor) { hintedEditor.PlaceholderText = text; hintedEditor.PlaceholderTextColor = ToColor(n[0]); }
                    break;
                case Op.InputType: SetInputType(view, (InputMethod.PanelLayoutType)(int)n[0]); break;
                case Op.Secure:
                    ((TextField)view).SetHiddenInput(new Tizen.NUI.Text.HiddenInput { Mode = n[0] != 0 ? HiddenInputModeType.ShowLastCharacter : HiddenInputModeType.HideNone, SubstituteCharacter = '•', ShowLastCharacterDuration = 1000 });
                    break;
                case Op.MaxLength: if (view is TextField limited) limited.MaxLength = (int)n[0]; else ((TextEditor)view).MaxLength = (int)n[0]; break;
                case Op.Editable: if (view is TextField editable) editable.EnableEditing = n[0] != 0; else ((TextEditor)view).EnableEditing = n[0] != 0; break;
                case Op.Select: if (view is TextField selected) selected.SelectText((int)n[0], (int)n[1]); else ((TextEditor)view).SelectText((int)n[0], (int)n[1]); break;
                case Op.InputText: if (view is TextField input) input.Text = text; else ((TextEditor)view).Text = text; break;

                case Op.Edit:
                    // 1: start editing, 0: stop and return the key focus to the parent view, 2: stop, another view has the focus
                    if (n[0] == 1) view.KeyInputFocus = true;
                    else InputOf(view).HideInputPanel();
                    if (n[0] == 0) ((View)view.GetParent()).KeyInputFocus = true;
                    break;

                case Op.WindowStart: StartWindow(); break;
                case Op.WindowSize: using (var size = Window.Instance.WindowSize) return Pack(size.Width, size.Height);
                case Op.WindowColor: Window.Instance.BackgroundColor = ToColor(n[0]); break;
                case Op.AddRoot: Window.Instance.Add(view); break;
                case Op.RemoveRoot: Window.Instance.Remove(view); break;
                case Op.Dpi: return Window.Instance.Dpi.X;
                case Op.Frames: (s_frames ??= new FrameClock(time => Send(0, EventKind.Tick, time))).Running = n[0] != 0; break;
                case Op.Exit: NUIApplicationBase.Current.Exit(); break;
                default: throw new ArgumentException("unknown operation");
            }
            return 0;
        }

        private static View New(Kind kind) => kind switch
        {
            Kind.Label => new TextLabel(""),
            Kind.Image => new ImageView(),
            Kind.Field => new TextField { VerticalAlignment = VerticalAlignment.Center, EnableGrabHandle = false },
            Kind.Editor => new TextEditor { EnableGrabHandle = false },
            _ => new View(),
        };

        private static double Pack(double width, double height) => Math.Ceiling(width) * 1048576 + Math.Ceiling(height);

        private static Color ToColor(double value)
        {
            var argb = (uint)value;
            return new Color(((argb >> 16) & 255) / 255f, ((argb >> 8) & 255) / 255f, (argb & 255) / 255f, (argb >> 24) / 255f);
        }

        private static Rotation Turn(double degrees, Vector3 axis) => new Rotation(new Radian((float)(degrees * Math.PI / 180)), axis);

        /// <summary>Measures the text: its natural size, or its height when wrapped at `width` (0: no limit).</summary>
        private static double Measure(View view, float width)
        {
            using (var natural = view.NaturalSize)
                return width <= 0 || natural.Width <= width ? Pack(natural.Width, natural.Height) : Pack(width, view.GetHeightForWidth(width));
        }

        private static readonly string[] s_weights = { "thin", "extraLight", "light", "normal", "medium", "semiBold", "bold", "extraBold", "black" };

        /// <summary>Sets only the font properties that changed, because NUI lays out the text again for each one.</summary>
        private static void SetFont(int id, View view, float size, int weight, bool italic, string family)
        {
            var key = weight * 2 + (italic ? 1 : 0);
            // NUI's defaults: weight 400, upright, the system font
            if (!s_fonts.TryGetValue(id, out var old)) old = (0, 800, "");
            s_fonts[id] = (size, key, family);
            if (!s_fontStyles.TryGetValue(key, out var style))
            {
                style = new PropertyMap();
                style.Add("weight", new PropertyValue(s_weights[Math.Clamp(weight / 100 - 1, 0, 8)]));
                style.Add("slant", new PropertyValue(italic ? "italic" : "normal"));
                s_fontStyles[key] = style;
            }
            if (view is TextLabel label)
            {
                if (size != old.size) label.PixelSize = size;
                if (family != old.family) label.FontFamily = family;
                if (key != old.key) label.FontStyle = style;
            }
            else if (view is TextField field)
            {
                if (size != old.size) field.PixelSize = size;
                if (family != old.family) field.FontFamily = family;
                if (key != old.key) field.FontStyle = style;
            }
            else if (view is TextEditor editor)
            {
                if (size != old.size) editor.PixelSize = size;
                if (family != old.family) editor.FontFamily = family;
                if (key != old.key) editor.FontStyle = style;
            }
        }

        /// <summary>n: the line's start and end around the center (-0.5 to 0.5), then offset and color of each stop.</summary>
        private static void SetGradient(View view, double* n, int count)
        {
            var offsets = new PropertyArray();
            var colors = new PropertyArray();
            for (var i = 4; i + 1 < count; i += 2)
            {
                offsets.Add(new PropertyValue((float)n[i]));
                colors.Add(new PropertyValue(ToColor(n[i + 1])));
            }
            using (var gradient = new GradientVisual
            {
                StartPosition = new Vector2((float)n[0], (float)n[1]),
                EndPosition = new Vector2((float)n[2], (float)n[3]),
                StopOffset = offsets,
                StopColor = colors,
            })
                view.Background = gradient.OutputVisualMap;
        }

        private static void SetInputType(View view, InputMethod.PanelLayoutType layout)
        {
            var map = new InputMethod { PanelLayout = layout }.OutputMap;
            if (view is TextField field) field.InputMethodSettings = map;
            else if (view is TextEditor editor) editor.InputMethodSettings = map;
        }

        private static readonly string[] s_properties = { "PositionX", "PositionY", "Opacity", "Orientation" };

        /// <summary>n: property, value, duration (0: at once), and whether it repeats. An orientation is in degrees.</summary>
        private static void Animate(int id, View view, double* n, string text)
        {
            StopAnimation(id);
            if (n[2] <= 0)
            {
                if (n[0] == 0) view.PositionX = (float)n[1];
                else if (n[0] == 1) view.PositionY = (float)n[1];
                else if (n[0] == 2) view.Opacity = (float)n[1];
                return;
            }
            var animation = new Animation((int)n[2]) { Looping = n[3] != 0 };
            var property = s_properties[(int)n[0]];
            var curve = new AlphaFunction(n[3] != 0 ? AlphaFunction.BuiltinFunctions.Linear : AlphaFunction.BuiltinFunctions.EaseOut);
            if (property == "Orientation")
            {
                // a full turn ends where it starts, so it needs steps in between
                using (var steps = new KeyFrames())
                {
                    for (var i = 0; i <= 4; i++) steps.Add(i / 4f, Turn(n[1] * i / 4, Vector3.ZAxis));
                    animation.AnimateBetween(view, property, steps, Animation.Interpolation.Linear, curve);
                }
            }
            else animation.AnimateTo(view, property, (float)n[1], curve);
            s_animations[id] = animation;
            animation.Play();
        }

        private static void StopAnimation(int id)
        {
            if (s_animations.Remove(id, out var animation))
            {
                animation.Stop();
                animation.Dispose();
            }
        }

        private static bool Send(int id, EventKind kind, double a = 0, double b = 0, double c = 0, string text = null)
        {
            if (text == null) return ns_nui_event(id, (int)kind, a, b, c, null, 0) != 0;
            var bytes = System.Text.Encoding.UTF8.GetBytes(text + "\0");
            fixed (byte* p = bytes) return ns_nui_event(id, (int)kind, a, b, c, p, bytes.Length - 1) != 0;
        }

        private static InputMethodContext InputOf(View view) => view is TextField field ? field.GetInputMethodContext() : ((TextEditor)view).GetInputMethodContext();

        private static void Listen(int id, View view, EventKind kind)
        {
            switch (kind)
            {
                case EventKind.Focus:
                    view.FocusGained += (_, _) => Send(id, EventKind.Focus);
                    view.FocusLost += (_, _) => Send(id, EventKind.Blur);
                    break;
                case EventKind.Touch:
                    view.TouchEvent += (_, e) =>
                    {
                        using (var at = e.Touch.GetLocalPosition(0)) return Send(id, EventKind.Touch, (int)e.Touch.GetState(0), at.X, at.Y);
                    };
                    break;
                case EventKind.Text:
                    if (view is TextField field) field.TextChanged += (_, _) => Send(id, EventKind.Text, text: field.Text);
                    else if (view is TextEditor editor) editor.TextChanged += (_, _) => Send(id, EventKind.Text, text: editor.Text);
                    break;
                case EventKind.Keyboard:
                    InputOf(view).StatusChanged += (_, e) => Send(id, EventKind.Keyboard, e.StatusChanged ? 1 : 0);
                    break;
                case EventKind.Ready: ((ImageView)view).ResourceReady += (_, _) => Send(id, EventKind.Ready); break;
            }
        }

        private static void StartWindow()
        {
            var window = Window.Instance;
            // the arrow keys go to the nearest focusable view in that direction
            FocusManager.Instance.EnableDefaultAlgorithm(true);
            // core shows the focus itself
            FocusManager.Instance.FocusIndicator = new View();
            // before NUI, as the arrow keys also change pickers and sliders
            window.InterceptKeyEvent += (_, e) => Send(0, EventKind.Key, e.Key.State == Key.StateType.Down ? 1 : 0, text: e.Key.KeyPressedName);
            window.Resized += (_, e) => Send(0, EventKind.Resized);
            window.VisibilityChanged += (_, e) => Send(0, EventKind.Visibility, e.Visibility ? 1 : 0);
        }
    }
}
