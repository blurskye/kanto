#include <OpenGL/OpenGL.h>
#include <OpenGL/gl.h>
#include <stdbool.h>
#include <stdio.h>

static bool probe(const char *name, const CGLPixelFormatAttribute *attrs) {
    CGLPixelFormatObj format = NULL;
    CGLContextObj context = NULL;
    GLint count = 0;
    CGLError error = CGLChoosePixelFormat(attrs, &format, &count);
    if (error != kCGLNoError || !format || count == 0) {
        printf("%s: no pixel format (count %d, error %d: %s)\n",
               name, count, error, CGLErrorString(error));
        if (format) CGLReleasePixelFormat(format);
        return false;
    }
    error = CGLCreateContext(format, NULL, &context);
    CGLReleasePixelFormat(format);
    if (error == kCGLNoError && context) {
        error = CGLSetCurrentContext(context);
        if (error == kCGLNoError) {
            printf("%s: renderer %s; OpenGL %s\n", name,
                   glGetString(GL_RENDERER), glGetString(GL_VERSION));
            CGLSetCurrentContext(NULL);
            CGLReleaseContext(context);
            return true;
        }
    }
    printf("%s: no current context (error %d: %s)\n",
           name, error, CGLErrorString(error));
    if (context) CGLReleaseContext(context);
    return false;
}

int main(void) {
    const CGLPixelFormatAttribute hardware_core[] = {
        kCGLPFAAllowOfflineRenderers, kCGLPFAAccelerated,
        kCGLPFAOpenGLProfile, kCGLOGLPVersion_3_2_Core, 0
    };
    const CGLPixelFormatAttribute hardware_compat[] = {
        kCGLPFAAllowOfflineRenderers, kCGLPFAAccelerated, 0
    };
    const CGLPixelFormatAttribute any_core[] = {
        kCGLPFAAllowOfflineRenderers, kCGLPFAOpenGLProfile,
        kCGLOGLPVersion_3_2_Core, 0
    };
    bool core = probe("Accelerated CGL core (WebRender first choice)", hardware_core);
    bool compat = probe("Accelerated CGL compatibility (WebRender fallback)", hardware_compat);
    probe("CGL core without acceleration requirement", any_core);
    printf("Accelerated WebRender context available: %s\n", core || compat ? "yes" : "no");
    return 0;
}
