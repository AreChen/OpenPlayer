// Only the host creates shared storage. No public IOSurface IDs, names
// derived from media, or GPU handles supplied by the decoder.
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#import <CoreVideo/CoreVideo.h>
#include <stdatomic.h>
#import <IOSurface/IOSurface.h>
#include <OpenGL/OpenGL.h>
#include <OpenGL/CGLIOSurface.h>
#include <OpenGL/gl3.h>
#include <mach/mach.h>
#include <servers/bootstrap.h>
#include <bsm/libbsm.h>
#include <dlfcn.h>

enum { MaxBytes = 36 * 1024 * 1024, Count = 6, Request = 77, Offer = 78 };

typedef struct {
    mach_msg_header_t header;
    mach_msg_body_t body;
    mach_msg_port_descriptor_t slots[Count];
} OfferMessage;

@interface OPVideoPool : NSObject {
@public
    atomic_uint leased;
    IOSurfaceRef surfaces[Count];
    mach_port_t port;
    id<MTLCommandQueue> queue;
    id<MTLBuffer> buffer;
    id<MTLTexture> textures[Count];
    CGLContextObj context;
    GLuint texture[Count], frame[Count+1], local;
    unsigned width, height;
    unsigned localWidth, localHeight;
}
@end

// The attachment belongs to this particular pixel buffer, not the underlying
// cross-process IOSurface. GPUI retains it in each command buffer using it.
@interface OPFrameLease : NSObject {
@public
    OPVideoPool *owner;
    unsigned bit;
}
@end
@implementation OPFrameLease
- (void)dealloc {
    atomic_fetch_and(&owner->leased, ~bit);
}
@end

unsigned op_pool_busy(void *pool) {
    OPVideoPool *p = (__bridge OPVideoPool *)pool;
    return atomic_load(&p->leased);
}

CVPixelBufferRef op_pool_frame(void *pool, unsigned slot, unsigned w, unsigned h) {
    @autoreleasepool {
        OPVideoPool *p = (__bridge OPVideoPool *)pool;
        if (slot >= Count || !w || !h || w > p->width || h > p->height) return NULL;
        CVPixelBufferRef buffer = NULL;
        if (CVPixelBufferCreateWithIOSurface(NULL, p->surfaces[slot], NULL, &buffer)) return NULL;
        // Aperture offsets use raster coordinates; GetCleanRect returns y up.
        NSDictionary *rect = @{
            (id)kCVImageBufferCleanApertureWidthKey: @(w),
            (id)kCVImageBufferCleanApertureHeightKey: @(h),
            (id)kCVImageBufferCleanApertureHorizontalOffsetKey: @((w - (double)p->width) / 2),
            (id)kCVImageBufferCleanApertureVerticalOffsetKey: @((h - (double)p->height) / 2)
        };
        CVBufferSetAttachment(buffer, kCVImageBufferCleanApertureKey,
            (__bridge CFDictionaryRef)rect, kCVAttachmentMode_ShouldNotPropagate);
        if (!CGRectEqualToRect(CVImageBufferGetCleanRect(buffer), CGRectMake(0, p->height-h, w, h))) {
            CFRelease(buffer);
            return NULL;
        }
        CVBufferSetAttachment(buffer, kCVImageBufferAlphaChannelIsOpaque,
            kCFBooleanTrue, kCVAttachmentMode_ShouldNotPropagate);
        OPFrameLease *lease = [OPFrameLease new];
        lease->owner = p;
        lease->bit = 1u << slot;
        atomic_fetch_or(&p->leased, lease->bit);
        CVBufferSetAttachment(buffer, CFSTR("dev.openplayer.frame-lease"),
            (__bridge CFTypeRef)lease, kCVAttachmentMode_ShouldNotPropagate);
        return buffer;
    }
}

@implementation OPVideoPool
- (void)dealloc {
    if (port) mach_port_destroy(mach_task_self(), port);
    if (context) {
        CGLSetCurrentContext(NULL);
        CGLReleaseContext(context);
    }
    for (unsigned i = 0; i < Count; i++)
        if (surfaces[i]) CFRelease(surfaces[i]);
}
@end

void op_pool_release(void *pool) {
    CFRelease(pool);
}

// CVPixelBuffer owns its IOSurface. Retain only the lease mask, not all six
// surfaces or the readback resources, while the final Metal draws finish.
void op_pool_retire(void *pool) {
    OPVideoPool *p = (__bridge OPVideoPool *)pool;
    for (unsigned i = 0; i < Count; i++) {
        p->textures[i] = nil;
        CFRelease(p->surfaces[i]);
        p->surfaces[i] = NULL;
    }
    p->buffer = nil;
    p->queue = nil;
}

static bool validSurface(OPVideoPool *p, IOSurfaceRef s) {
    size_t row = (size_t)p->width * 4;
    return s && IOSurfaceGetWidth(s) == p->width && IOSurfaceGetHeight(s) == p->height &&
        IOSurfaceGetBytesPerRow(s) == row && IOSurfaceGetBytesPerElement(s) == 4 &&
        IOSurfaceGetAllocSize(s) >= row * p->height && IOSurfaceGetAllocSize(s) <= MaxBytes &&
        IOSurfaceGetPixelFormat(s) == 'BGRA';
}

void *op_pool_create(const char *name, unsigned width, unsigned height) {
    @autoreleasepool {
        OPVideoPool *p = [OPVideoPool new];
        if (!width || !height || width > 4096 || height > 4096 || width*height > MaxBytes/4)
            return NULL;
        p->width = width;
        p->height = height;
        NSDictionary *options = @{
            (id)kIOSurfaceWidth: @(p->width), (id)kIOSurfaceHeight: @(p->height),
            (id)kIOSurfaceBytesPerRow: @(p->width*4), (id)kIOSurfaceBytesPerElement: @4,
            (id)kIOSurfacePixelFormat: @((uint32_t)'BGRA')
        };
        for (unsigned i = 0; i < Count; i++) {
            p->surfaces[i] = IOSurfaceCreate((__bridge CFDictionaryRef)options);
            if (!validSurface(p, p->surfaces[i])) return NULL;
        }
        if (mach_port_allocate(mach_task_self(), MACH_PORT_RIGHT_RECEIVE, &p->port) ||
            mach_port_insert_right(mach_task_self(), p->port, p->port, MACH_MSG_TYPE_MAKE_SEND) ||
            bootstrap_register(bootstrap_port, (char *)name, p->port)) return NULL;
        return (__bridge_retained void *)p;
    }
}

bool op_pool_offer(void *pool, pid_t pid) {
    OPVideoPool *p = (__bridge OPVideoPool *)pool;
    struct { mach_msg_header_t header; mach_msg_audit_trailer_t audit; } r = {0};
    kern_return_t status = mach_msg(&r.header, MACH_RCV_MSG | MACH_RCV_TIMEOUT |
        MACH_RCV_TRAILER_ELEMENTS(MACH_RCV_TRAILER_AUDIT), 0, sizeof r, p->port, 2000, 0);
    mach_port_destroy(mach_task_self(), p->port);
    p->port = MACH_PORT_NULL;
    if (status) return false;
    // Authenticate the sender using the kernel trailer, not the nonce alone.
    if (r.header.msgh_size != sizeof r.header || r.header.msgh_id != Request ||
        (r.header.msgh_bits & MACH_MSGH_BITS_COMPLEX) ||
        MACH_MSGH_BITS_REMOTE(r.header.msgh_bits) != MACH_MSG_TYPE_PORT_SEND_ONCE ||
        r.audit.msgh_trailer_size < sizeof r.audit || audit_token_to_pid(r.audit.msgh_audit) != pid) {
        mach_msg_destroy(&r.header);
        return false;
    }
    OfferMessage m = {0};
    m.header.msgh_bits = MACH_MSGH_BITS_COMPLEX | MACH_MSGH_BITS(MACH_MSG_TYPE_MOVE_SEND_ONCE, 0);
    m.header.msgh_remote_port = r.header.msgh_remote_port;
    m.header.msgh_size = sizeof m;
    m.header.msgh_id = Offer;
    for (unsigned i = 0; i < Count; i++) {
        m.slots[i].name = IOSurfaceCreateMachPort(p->surfaces[i]);
        if (!m.slots[i].name) {
            mach_msg_destroy(&m.header);
            return false;
        }
        m.slots[i].disposition = MACH_MSG_TYPE_MOVE_SEND;
        m.slots[i].type = MACH_MSG_PORT_DESCRIPTOR;
        m.body.msgh_descriptor_count++;
    }
    if (mach_msg(&m.header, MACH_SEND_MSG | MACH_SEND_TIMEOUT, sizeof m, 0, 0, 1000, 0)) {
        mach_msg_destroy(&m.header);
        return false;
    }
    return true;
}

static bool importSurfaces(OPVideoPool *p, const char *name) {
    mach_port_t host;
    if (mach_port_allocate(mach_task_self(), MACH_PORT_RIGHT_RECEIVE, &p->port) ||
        bootstrap_look_up(bootstrap_port, (char *)name, &host)) return false;
    mach_msg_header_t request = {
        .msgh_bits = MACH_MSGH_BITS(MACH_MSG_TYPE_COPY_SEND, MACH_MSG_TYPE_MAKE_SEND_ONCE),
        .msgh_size = sizeof request, .msgh_remote_port = host,
        .msgh_local_port = p->port, .msgh_id = Request
    };
    kern_return_t status = mach_msg(&request, MACH_SEND_MSG | MACH_SEND_TIMEOUT,
        sizeof request, 0, 0, 1000, 0);
    mach_port_deallocate(mach_task_self(), host);
    struct { OfferMessage m; mach_msg_max_trailer_t trailer; } r = {0};
    if (status || mach_msg(&r.m.header, MACH_RCV_MSG | MACH_RCV_TIMEOUT,
        0, sizeof r, p->port, 2500, 0)) return false;
    mach_port_destroy(mach_task_self(), p->port);
    p->port = MACH_PORT_NULL;
    bool valid = r.m.header.msgh_size == sizeof r.m && r.m.header.msgh_id == Offer &&
        (r.m.header.msgh_bits & MACH_MSGH_BITS_COMPLEX) && r.m.body.msgh_descriptor_count == Count;
    for (unsigned i = 0; valid && i < Count; i++) {
        mach_msg_port_descriptor_t d = r.m.slots[i];
        if (d.type != MACH_MSG_PORT_DESCRIPTOR || d.disposition != MACH_MSG_TYPE_PORT_SEND) {
            valid = false;
            break;
        }
        IOSurfaceRef s = p->surfaces[i] = IOSurfaceLookupFromMachPort(d.name);
        valid = validSurface(p, s);
    }
    mach_msg_destroy(&r.m.header);
    return valid;
}

// Consume only the host-requested rectangle, after glFinish and before ACK.
// Never take an IOSurface CPU lock held by a potentially unresponsive worker.
bool op_pool_copy(void *pool, unsigned slot, unsigned w, unsigned h, uint8_t *dst) {
    @autoreleasepool {
        OPVideoPool *p = (__bridge OPVideoPool *)pool;
        if (slot >= Count || !w || !h || w > p->width || h > p->height) return false;
        if (!p->textures[slot]) {
            id<MTLDevice> device = p->queue.device ?: MTLCreateSystemDefaultDevice();
            if (!p->queue) p->queue = [device newCommandQueue];
            if (!p->buffer)
                p->buffer = [device newBufferWithLength:p->width*p->height*4 options:MTLResourceStorageModeShared];
            if (!p->queue || !p->buffer) return false;
            MTLTextureDescriptor *desc = [MTLTextureDescriptor
                texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm
                width:p->width height:p->height mipmapped:NO];
            desc.storageMode = MTLStorageModeShared;
            desc.usage = MTLTextureUsageShaderRead;
            p->textures[slot] = [device newTextureWithDescriptor:desc iosurface:p->surfaces[slot] plane:0];
            if (!p->textures[slot]) return false;
        }
        id<MTLCommandBuffer> cb = [p->queue commandBuffer];
        id<MTLBlitCommandEncoder> enc = [cb blitCommandEncoder];
        if (!enc) return false;
        [enc copyFromTexture:p->textures[slot] sourceSlice:0 sourceLevel:0
            sourceOrigin:MTLOriginMake(0,0,0) sourceSize:MTLSizeMake(w,h,1)
            toBuffer:p->buffer destinationOffset:0 destinationBytesPerRow:p->width*4
            destinationBytesPerImage:0];
        [enc endEncoding];
        dispatch_semaphore_t done = dispatch_semaphore_create(0);
        [cb addCompletedHandler:^(id<MTLCommandBuffer> _) { dispatch_semaphore_signal(done); }];
        [cb commit];
        if (dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC)) ||
            cb.status != MTLCommandBufferStatusCompleted) return false;
        const uint8_t *src = p->buffer.contents;
        for (unsigned y = 0; y < h; y++)
            memcpy(dst + y*w*4, src + y*p->width*4, w*4);
        return true;
    }
}

void *op_gl_proc(void *unused, const char *name) {
    (void)unused;
    return dlsym(RTLD_DEFAULT, name);
}

static bool bindTargets(OPVideoPool *p) {
    glGenTextures(Count, p->texture);
    glGenFramebuffers(Count+1, p->frame);
    glGenRenderbuffers(1, &p->local);
    for (unsigned i = 0; i < Count; i++) {
        glBindTexture(GL_TEXTURE_RECTANGLE, p->texture[i]);
        if (CGLTexImageIOSurface2D(CGLGetCurrentContext(), GL_TEXTURE_RECTANGLE, GL_RGBA8, p->width, p->height,
            GL_BGRA, GL_UNSIGNED_INT_8_8_8_8_REV, p->surfaces[i], 0)) return false;
        glBindFramebuffer(GL_FRAMEBUFFER, p->frame[i]);
        glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_RECTANGLE, p->texture[i], 0);
        if (glCheckFramebufferStatus(GL_FRAMEBUFFER) != GL_FRAMEBUFFER_COMPLETE) return false;
    }
    glBindTexture(GL_TEXTURE_RECTANGLE, 0);
    glBindFramebuffer(GL_FRAMEBUFFER, 0);
    if (glGetError()) return false;
    return true;
}

static void deleteTargets(OPVideoPool *p) {
    glBindTexture(GL_TEXTURE_RECTANGLE, 0);
    glBindFramebuffer(GL_FRAMEBUFFER, 0);
    glDeleteFramebuffers(Count+1, p->frame);
    glDeleteRenderbuffers(1, &p->local);
    glDeleteTextures(Count, p->texture);
}

// Called only by the CGL owner between completed renders. Transfer the context
// only after all new FBOs exist, so a rejected offer leaves the old pool usable.
void *op_gl_replace(void *pool, const char *name, unsigned width, unsigned height) {
    @autoreleasepool {
        OPVideoPool *old = (__bridge OPVideoPool *)pool;
        if (old->context != CGLGetCurrentContext()) return NULL;
        OPVideoPool *p = [OPVideoPool new];
        p->width = width;
        p->height = height;
        if (!importSurfaces(p, name)) return NULL;
        if (!bindTargets(p)) {
            deleteTargets(p);
            glGetError();
            return NULL;
        }
        deleteTargets(old);
        p->context = old->context;
        old->context = NULL;
        return (__bridge_retained void *)p;
    }
}

void *op_gl_join(const char *name, unsigned width, unsigned height) {
    @autoreleasepool {
        OPVideoPool *p = [OPVideoPool new];
        p->width = width;
        p->height = height;
        if (!importSurfaces(p, name)) return NULL;
        CGLPixelFormatAttribute attrs[] = { kCGLPFAOpenGLProfile,
            (CGLPixelFormatAttribute)kCGLOGLPVersion_GL4_Core, kCGLPFAAccelerated, 0 };
        CGLPixelFormatObj format = NULL;
        GLint count;
        if (CGLChoosePixelFormat(attrs, &format, &count) || !format) return NULL;
        CGLError error = CGLCreateContext(format, NULL, &p->context);
        CGLReleasePixelFormat(format);
        if (error || CGLSetCurrentContext(p->context)) return NULL;
        if (!bindTargets(p)) return NULL;
        return (__bridge_retained void *)p;
    }
}

// Larger displays use a worker-local target and the existing packed pixel
// transport. Never crop, stretch or cap the requested viewport to the pool.
unsigned op_gl_target(void *pool, unsigned slot, unsigned w, unsigned h) {
    OPVideoPool *p = (__bridge OPVideoPool *)pool;
    if (slot < Count) {
        if (p->localWidth) {
            // Drop an oversized fallback target even when the original shared
            // pool still fits and no new generation is required.
            glBindFramebuffer(GL_FRAMEBUFFER, p->frame[Count]);
            glFramebufferRenderbuffer(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_RENDERBUFFER, 0);
            glBindFramebuffer(GL_FRAMEBUFFER, 0);
            glDeleteRenderbuffers(1, &p->local);
            glGenRenderbuffers(1, &p->local);
            p->localWidth = p->localHeight = 0;
        }
        return w <= p->width && h <= p->height ? p->frame[slot] : 0;
    }
    if (slot != Count || !w || !h || w > 16384 || h > 16384) return 0;
    if (p->localWidth != w || p->localHeight != h) {
        p->localWidth = p->localHeight = 0;
        glBindRenderbuffer(GL_RENDERBUFFER, p->local);
        glRenderbufferStorage(GL_RENDERBUFFER, GL_RGBA8, w, h);
        glBindRenderbuffer(GL_RENDERBUFFER, 0);
        glBindFramebuffer(GL_FRAMEBUFFER, p->frame[Count]);
        glFramebufferRenderbuffer(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_RENDERBUFFER, p->local);
        GLenum status = glCheckFramebufferStatus(GL_FRAMEBUFFER);
        glBindFramebuffer(GL_FRAMEBUFFER, 0);
        if (glGetError() || status != GL_FRAMEBUFFER_COMPLETE) return 0;
        p->localWidth = w;
        p->localHeight = h;
    }
    return p->frame[Count];
}

bool op_gl_finish(void *pool, unsigned slot, unsigned w, unsigned h, uint8_t *pixels) {
    OPVideoPool *p = (__bridge OPVideoPool *)pool;
    if (slot == Count) {
        if (!pixels || w != p->localWidth || h != p->localHeight) return false;
        glBindFramebuffer(GL_READ_FRAMEBUFFER, p->frame[Count]);
        glBindBuffer(GL_PIXEL_PACK_BUFFER, 0);
        glPixelStorei(GL_PACK_ROW_LENGTH, 0);
        glPixelStorei(GL_PACK_SKIP_ROWS, 0);
        glPixelStorei(GL_PACK_SKIP_PIXELS, 0);
        glPixelStorei(GL_PACK_ALIGNMENT, 4);
        glReadPixels(0, 0, w, h, GL_BGRA, GL_UNSIGNED_INT_8_8_8_8_REV, pixels);
        glBindFramebuffer(GL_READ_FRAMEBUFFER, 0);
    }
    glFinish();
    return glGetError() == GL_NO_ERROR;
}
