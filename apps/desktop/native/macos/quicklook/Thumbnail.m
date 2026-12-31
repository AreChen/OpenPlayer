// A Quick Look request grants a file, not a directory. Do not pass its path
// to a player, discover neighbours or use the user's OpenPlayer profile.
#import <QuickLookThumbnailing/QuickLookThumbnailing.h>
#include <mpv/client.h>
#include <mpv/render.h>
#include <mpv/stream_cb.h>
#include <fcntl.h>
#include <sys/stat.h>
#include <unistd.h>
#include <time.h>

typedef struct {
    int fd;
    int64_t length, offset;
    uint64_t remaining, deadline;
} Input;

static int64_t read_bytes(void *ctx, char *buf, uint64_t count) {
    Input *in = ctx;
    if (!in->remaining || clock_gettime_nsec_np(CLOCK_MONOTONIC) >= in->deadline) return -1;
    ssize_t n = pread(in->fd, buf, MIN(count, in->remaining), in->offset);
    if (n > 0) {
        in->remaining -= n;
        in->offset += n;
    }
    return n;
}

static int64_t seek_to(void *ctx, int64_t offset) {
    Input *in = ctx;
    if (offset < 0 || offset > in->length) return -1;
    return in->offset = offset;
}

static int64_t length(void *ctx) { return ((Input *)ctx)->length; }
static void done(void *ctx) { (void)ctx; }

static int open_stream(void *ctx, char *uri, mpv_stream_cb_info *info) {
    if (strcmp(uri, "opthumb://input.mkv")) return MPV_ERROR_LOADING_FAILED;
    *info = (mpv_stream_cb_info){.cookie = ctx, .read_fn = read_bytes, .seek_fn = seek_to,
                                 .size_fn = length, .close_fn = done};
    return 0;
}

static BOOL configure(mpv_handle *mpv) {
    const char *options[][2] = {
        {"config", "no"}, {"load-scripts", "no"}, {"autoload-files", "no"},
        {"access-references", "no"}, {"ordered-chapters", "no"}, {"demuxer", "mkv"},
        {"audio", "no"}, {"sub", "no"}, {"embeddedfonts", "no"}, {"pause", "yes"},
        {"start", "12%"},
        {"vo", "libmpv"}, {"hwdec", "no"}, {"vd-lavc-threads", "2"},
        {"vd-lavc-o", "max_pixels=16777216"}, {"demuxer-max-bytes", "4MiB"},
        {"demuxer-max-back-bytes", "0"}, {"cache", "no"}, {"osd-level", "0"}
    };
    for (size_t i = 0; i < sizeof(options)/sizeof(options[0]); i++) {
        if (mpv_set_option_string(mpv, options[i][0], options[i][1]) < 0) return NO;
    }
    for (NSString *key in @[@"osc", @"ytdl"]) {
        int result = mpv_set_option_string(mpv, key.UTF8String, "no");
        if (result < 0 && result != MPV_ERROR_OPTION_NOT_FOUND) return NO;
    }
    return mpv_initialize(mpv) >= 0;
}

static CGImageRef frame(mpv_handle *mpv, mpv_render_context *render, CGSize limit, CGFloat scale) {
    int64_t w = 0, h = 0;
    if (mpv_get_property(mpv, "dwidth", MPV_FORMAT_INT64, &w) < 0 ||
        mpv_get_property(mpv, "dheight", MPV_FORMAT_INT64, &h) < 0 ||
        w <= 0 || w > 16384 || h <= 0 || h > 16384) return NULL;
    double factor = MIN(MIN(limit.width / w, limit.height / h) * scale, 768.0 / MAX(w,h));
    int size[] = {MAX(1, (int)round(w * factor)), MAX(1, (int)round(h * factor))};
    size_t stride = (size[0] * 4 + 63) & ~63;
    void *pixels = NULL;
    if (posix_memalign(&pixels, 64, size[1] * stride)) return NULL;
    memset(pixels, 0, size[1] * stride);
    int block = 0;
    mpv_render_param params[] = {
        {MPV_RENDER_PARAM_SW_SIZE, size}, {MPV_RENDER_PARAM_SW_FORMAT, "rgb0"},
        {MPV_RENDER_PARAM_SW_STRIDE, &stride}, {MPV_RENDER_PARAM_SW_POINTER, pixels},
        {MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME, &block}, {0}
    };
    CGImageRef image = NULL;
    if (mpv_render_context_render(render, params) >= 0) {
        CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        CGContextRef context = CGBitmapContextCreate(pixels, size[0], size[1], 8, stride,
                                                     space, (CGBitmapInfo)kCGImageAlphaNoneSkipLast);
        if (context) {
            image = CGBitmapContextCreateImage(context);
            CGContextRelease(context);
        }
        CGColorSpaceRelease(space);
    }
    free(pixels);
    return image;
}

static CGImageRef thumbnail(NSURL *url, CGSize limit, CGFloat scale) {
    if (!url.isFileURL || ![url.pathExtension.lowercaseString isEqual:@"mkv"] ||
        !(scale > 0 && scale <= 8 && limit.width > 0 && limit.height > 0 &&
          limit.width <= 8192 && limit.height <= 8192)) return NULL;
    Input in = {.fd = open(url.fileSystemRepresentation, O_RDONLY | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK),
                .remaining = 32 * 1024 * 1024,
                .deadline = clock_gettime_nsec_np(CLOCK_MONOTONIC) + 2500000000ULL};
    if (in.fd < 0) return NULL;
    struct stat st;
    unsigned char magic[4];
    mpv_handle *mpv = NULL;
    mpv_render_context *render = NULL;
    CGImageRef image = NULL;
    mpv_render_param api[] = {{MPV_RENDER_PARAM_API_TYPE, MPV_RENDER_API_TYPE_SW}, {0}};
    const char *load[] = {"loadfile", "opthumb://input.mkv", NULL};
    if (fstat(in.fd, &st) || !S_ISREG(st.st_mode) ||
        pread(in.fd, magic, 4, 0) != 4 || memcmp(magic, "\x1a\x45\xdf\xa3", 4)) goto finish;
    in.length = st.st_size;
    mpv = mpv_create();
    if (!mpv || !configure(mpv) ||
        mpv_stream_cb_add_ro(mpv, "opthumb", &in, open_stream) < 0 ||
        mpv_render_context_create(&render, mpv, api) < 0 ||
        mpv_command_async(mpv, 1, load) < 0) goto finish;
    while (clock_gettime_nsec_np(CLOCK_MONOTONIC) < in.deadline) {
        mpv_event *event = mpv_wait_event(mpv, 0.02);
        if (event->error < 0 || event->event_id == MPV_EVENT_END_FILE ||
            event->event_id == MPV_EVENT_SHUTDOWN) break;
        if (event->event_id == MPV_EVENT_PLAYBACK_RESTART) {
            image = frame(mpv, render, limit, scale);
            break;
        }
    }
finish:
    if (render) mpv_render_context_free(render);
    if (mpv) mpv_terminate_destroy(mpv);
    close(in.fd);
    return image;
}

@interface OPThumbnail : QLThumbnailProvider
@end

@implementation OPThumbnail
- (void)provideThumbnailForFileRequest:(QLFileThumbnailRequest *)request
                     completionHandler:(void (^)(QLThumbnailReply *, NSError *))handler {
    static dispatch_semaphore_t gate;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ gate = dispatch_semaphore_create(1); });
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
        @autoreleasepool {
            CGImageRef image = NULL;
            if (!dispatch_semaphore_wait(gate, dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC))) {
                image = thumbnail(request.fileURL, request.maximumSize, request.scale);
                dispatch_semaphore_signal(gate);
            }
            if (!image) {
                handler(nil, [NSError errorWithDomain:NSCocoaErrorDomain code:NSFileReadUnknownError userInfo:nil]);
                return;
            }
            id retained = CFBridgingRelease(image);
            CGSize size = CGSizeMake(CGImageGetWidth(image), CGImageGetHeight(image));
            double ratio = MIN(request.maximumSize.width / size.width, request.maximumSize.height / size.height);
            size = CGSizeMake(size.width * ratio, size.height * ratio);
            handler([QLThumbnailReply replyWithContextSize:size drawingBlock:^BOOL(CGContextRef ctx) {
                CGContextDrawImage(ctx, (CGRect){CGPointZero, size}, (__bridge CGImageRef)retained);
                return YES;
            }], nil);
        }
    });
}
@end
