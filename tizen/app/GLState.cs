using System;
using System.Runtime.InteropServices;

namespace NativeScript
{
    /// <summary>
    /// The OpenGL ES state of NUI. NUI doesn't ask for it again after a native view has drawn, so
    /// its next views would be drawn with what that view has left behind.
    /// </summary>
    internal unsafe struct GLState
    {
        private const uint CullFace = 0x0B44, DepthTest = 0x0B71, Blend = 0x0BE2, ScissorTest = 0x0C11;
        private const uint Framebuffer = 0x8D40, ArrayBuffer = 0x8892, Texture2D = 0x0DE1, TextureExternal = 0x8D65, Texture0 = 0x84C0, UnpackAlignment = 0x0CF5;

        private fixed int _viewport[4];
        private fixed int _scissor[4];
        private fixed int _blend[4];
        private int _equation, _alphaEquation;
        private int _framebuffer, _program, _vertices, _buffer, _unit, _texture, _external, _alignment;
        private bool _culls, _tests, _blends, _clips;

        public static GLState Save()
        {
            var state = new GLState();
            glGetIntegerv(0x0BA2, state._viewport);
            glGetIntegerv(0x0C10, state._scissor);
            glGetIntegerv(0x80C9, &state._blend[0]);
            glGetIntegerv(0x80C8, &state._blend[1]);
            glGetIntegerv(0x80CB, &state._blend[2]);
            glGetIntegerv(0x80CA, &state._blend[3]);
            glGetIntegerv(0x8009, &state._equation);
            glGetIntegerv(0x883D, &state._alphaEquation);
            glGetIntegerv(0x8CA6, &state._framebuffer);
            glGetIntegerv(0x8B8D, &state._program);
            glGetIntegerv(0x85B5, &state._vertices);
            glGetIntegerv(0x8894, &state._buffer);
            glGetIntegerv(0x84E0, &state._unit);
            glGetIntegerv(UnpackAlignment, &state._alignment);
            glActiveTexture(Texture0);
            glGetIntegerv(0x8069, &state._texture);
            glGetIntegerv(0x8D67, &state._external);
            state._culls = glIsEnabled(CullFace) != 0;
            state._tests = glIsEnabled(DepthTest) != 0;
            state._blends = glIsEnabled(Blend) != 0;
            state._clips = glIsEnabled(ScissorTest) != 0;
            return state;
        }

        public void Restore()
        {
            glBindFramebuffer(Framebuffer, (uint)_framebuffer);
            glViewport(_viewport[0], _viewport[1], _viewport[2], _viewport[3]);
            glScissor(_scissor[0], _scissor[1], _scissor[2], _scissor[3]);
            glBlendFuncSeparate((uint)_blend[0], (uint)_blend[1], (uint)_blend[2], (uint)_blend[3]);
            glBlendEquationSeparate((uint)_equation, (uint)_alphaEquation);
            glUseProgram((uint)_program);
            glBindVertexArray((uint)_vertices);
            glBindBuffer(ArrayBuffer, (uint)_buffer);
            glPixelStorei(UnpackAlignment, _alignment);
            glActiveTexture(Texture0);
            glBindTexture(Texture2D, (uint)_texture);
            glBindTexture(TextureExternal, (uint)_external);
            glActiveTexture((uint)_unit);
            Set(CullFace, _culls);
            Set(DepthTest, _tests);
            Set(Blend, _blends);
            Set(ScissorTest, _clips);
        }

        private static void Set(uint what, bool on)
        {
            if (on) glEnable(what);
            else glDisable(what);
        }

        private const string GL = "libGLESv2.so.2";

        [DllImport(GL)] private static extern void glGetIntegerv(uint name, int* value);
        [DllImport(GL)] private static extern byte glIsEnabled(uint what);
        [DllImport(GL)] private static extern void glEnable(uint what);
        [DllImport(GL)] private static extern void glDisable(uint what);
        [DllImport(GL)] private static extern void glViewport(int x, int y, int width, int height);
        [DllImport(GL)] private static extern void glScissor(int x, int y, int width, int height);
        [DllImport(GL)] private static extern void glBlendFuncSeparate(uint source, uint target, uint sourceAlpha, uint targetAlpha);
        [DllImport(GL)] private static extern void glBlendEquationSeparate(uint color, uint alpha);
        [DllImport(GL)] private static extern void glBindFramebuffer(uint target, uint framebuffer);
        [DllImport(GL)] private static extern void glUseProgram(uint program);
        [DllImport(GL)] private static extern void glBindVertexArray(uint array);
        [DllImport(GL)] private static extern void glBindBuffer(uint target, uint buffer);
        [DllImport(GL)] private static extern void glPixelStorei(uint name, int value);
        [DllImport(GL)] private static extern void glActiveTexture(uint unit);
        [DllImport(GL)] private static extern void glBindTexture(uint target, uint texture);
    }
}
