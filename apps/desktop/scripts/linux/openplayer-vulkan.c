// SPDX-License-Identifier: LGPL-2.1-or-later
// Linux AppImage only. Compiled inside the pinned mpv tree. This is a private
// render target, not an upstream mpv ABI or a new window system backend.
#include "config.h"
#include <fcntl.h>
#include <sys/stat.h>
#include <sys/sysmacros.h>
#include <unistd.h>
#include <mpv/render_gl.h>
#include "openplayer-offscreen.h"
// Must match crates/openplayer-renderer/src/vulkan.rs. The descriptor belongs
// to the worker. libplacebo duplicates it on import. No pointers cross IPC.
#define CAPABILITIES_PARAM 0x4f53
#define IMPORT_DMA_BUF (1u << 0)
struct frame {
    uint32_t width, height, slot;
    int32_t fd, status;
    void *pixels;
};

struct offscreen {
    struct mpvk_ctx vk;
    struct ra_tex wrapped;
    pl_fmt format;
    pl_tex color;
    pl_buf buffers[2];
    struct frame *pending;
    mpv_opengl_drm_params_v2 drm;
};

// VA-API can decode directly into surfaces imported by the Vulkan renderer.
// Only try the selected physical device's render node. No display or primary
// node is needed, and an unavailable node leaves Vulkan Video as a fallback.
static void attach_render_node(struct offscreen *p, struct ra *ra,
                               const VkPhysicalDeviceDrmPropertiesEXT *drm)
{
    if (!drm->hasRender || drm->renderMajor != 226 ||
        drm->renderMinor < 128 || drm->renderMinor > 255)
        return;
    char path[64];
    snprintf(path, sizeof(path), "/dev/dri/renderD%d", (int)drm->renderMinor);
    int fd = open(path, O_RDWR | O_NOFOLLOW | O_CLOEXEC);
    if (fd < 0)
        return;
    struct stat st;
    if (fstat(fd, &st) || !S_ISCHR(st.st_mode) ||
        st.st_rdev != makedev(drm->renderMajor, drm->renderMinor)) {
        close(fd);
        return;
    }
    p->drm.render_fd = fd;
    ra_add_native_resource(ra, "drm_params_v2", &p->drm);
}

static int init(struct libmpv_gpu_context *ctx, mpv_render_param *params)
{
    struct offscreen *p = ctx->priv = talloc_zero(NULL, struct offscreen);
    p->drm.fd = p->drm.render_fd = -1;
    struct mpvk_ctx *vk = &p->vk;
    if (!open_instance(ctx, vk) ||
        !open_device(ctx, vk, mp_get_config_group(p, ctx->global, &vulkan_conf)))
        return MPV_ERROR_UNSUPPORTED;
    p->format = pl_find_named_fmt(vk->gpu, "bgra8");
    const uint32_t need = PL_FMT_CAP_RENDERABLE | PL_FMT_CAP_BLITTABLE |
                          PL_FMT_CAP_HOST_READABLE;
    if (!p->format || (p->format->caps & need) != need)
        return MPV_ERROR_UNSUPPORTED;
    unsigned char *device = get_mpv_render_param(params, DEVICE_PARAM, NULL);
    VkPhysicalDeviceDrmPropertiesEXT drm = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DRM_PROPERTIES_EXT,
    };
    VkPhysicalDeviceIDProperties ids = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ID_PROPERTIES,
        .pNext = &drm,
    };
    VkPhysicalDeviceProperties2 props = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2,
        .pNext = &ids,
    };
    vkGetPhysicalDeviceProperties2(vk->vulkan->phys_device, &props);
    // GPU rendering and external buffer import are independent. The host
    // can always request a bounded BGRA transfer to its sealed memory.
    uint32_t *caps = get_mpv_render_param(params, CAPABILITIES_PARAM, NULL);
    if (caps)
        *caps = (vk->gpu->import_caps.buf & PL_HANDLE_DMA_BUF) ? IMPORT_DMA_BUF : 0;
    if (device) {
        memcpy(device, ids.deviceUUID, VK_UUID_SIZE);
        memcpy(device + VK_UUID_SIZE, ids.driverUUID, VK_UUID_SIZE);
    }
    attach_render_node(p, ctx->ra_ctx->ra, &drm);
    return 0;
}

static int wrap(struct libmpv_gpu_context *ctx, mpv_render_param *params,
                struct ra_tex **out)
{
    struct offscreen *p = ctx->priv;
    struct frame *f = get_mpv_render_param(params, TARGET_PARAM, NULL);
    if (!f || !valid_size(f->width, f->height) || f->slot >= MP_ARRAY_SIZE(p->buffers))
        return MPV_ERROR_INVALID_PARAMETER;
    // mpv queries the target size and wraps the same target again to draw.
    if (!f->status) {
        pl_gpu gpu = p->vk.gpu;
        if (!pl_tex_recreate(gpu, &p->color, pl_tex_params(
                .w = f->width, .h = f->height, .format = p->format,
                .renderable = true, .blit_dst = true, .host_readable = true)) ||
            !mppl_wrap_tex(ctx->ra_ctx->ra, p->color, &p->wrapped))
            return MPV_ERROR_UNSUPPORTED;

        size_t size = (size_t) f->width * f->height * 4;
        pl_buf *slot = &p->buffers[f->slot];
        if (f->pixels) {
            // The host permanently retired both slots on fallback. A skipped
            // frame has no target, so minimizing the window won't release them.
            for (int i = 0; i < MP_ARRAY_SIZE(p->buffers); ++i)
                pl_buf_destroy(gpu, &p->buffers[i]);
        } else if (f->fd >= 0) {
            if (!(gpu->import_caps.buf & PL_HANDLE_DMA_BUF))
                return MPV_ERROR_UNSUPPORTED;
            off_t capacity = lseek(f->fd, 0, SEEK_END);
            if (capacity < (off_t)size || capacity > 512 * 1024 * 1024)
                return MPV_ERROR_INVALID_PARAMETER;
            pl_buf_destroy(gpu, slot);
            *slot = pl_buf_create(gpu, pl_buf_params(
                .size = capacity, .import_handle = PL_HANDLE_DMA_BUF,
                .shared_mem = {.handle.fd = f->fd, .size = capacity}));
        }
        if (!f->pixels && (!*slot || (*slot)->params.size < size))
            return MPV_ERROR_UNSUPPORTED;
        f->status = 1;
        p->pending = f;
    }
    *out = &p->wrapped;
    return 0;
}

static void done(struct libmpv_gpu_context *ctx, bool display_synced)
{
    struct offscreen *p = ctx->priv;
    struct frame *f = p->pending;
    p->pending = NULL;
    if (!f)
        return;
    pl_gpu gpu = p->vk.gpu;
    pl_buf buf = f->pixels ? NULL : p->buffers[f->slot];
    // A buffer transfer stays on the device. A pointer is used only by
    // the compatibility path when the UI cannot consume external buffers.
    if (!pl_tex_download(gpu, pl_tex_transfer_params(
            .tex = p->color, .buf = buf, .ptr = f->pixels)))
        return;
    if (buf) {
        if (!pl_buf_export(gpu, buf))
            return;
        // Never acknowledge a slot still owned by the producer. The host
        // discards the entire pair on failure, including during pause.
        const int64_t deadline = mp_time_ns() + MP_TIME_S_TO_NS(1);
        while (pl_buf_poll(gpu, buf, 100000000)) {
            if (pl_gpu_is_failed(gpu) || mp_time_ns() >= deadline)
                return;
        }
    }
    // There is no swapchain to mark frame boundaries. Advance libplacebo's
    // allocator so idle slabs from previous window sizes can be reclaimed.
    // The export and its completion check above still own synchronization.
    pl_gpu_flush(gpu);
    if (!pl_gpu_is_failed(gpu))
        f->status = 2;
}

static void destroy(struct libmpv_gpu_context *ctx)
{
    struct offscreen *p = ctx->priv;
    if (!p)
        return;
    struct mpvk_ctx *vk = &p->vk;
    if (vk->gpu) {
        pl_gpu_finish(vk->gpu);
        for (int i = 0; i < MP_ARRAY_SIZE(p->buffers); ++i)
            pl_buf_destroy(vk->gpu, &p->buffers[i]);
        pl_tex_destroy(vk->gpu, &p->color);
    }
    close_device(ctx, vk);
    if (p->drm.render_fd >= 0)
        close(p->drm.render_fd);
    // libmpv_gpu owns and frees ctx->priv after this callback.
}

const struct libmpv_gpu_context_fns openplayer_vk = {
    .api_name = "openplayer-vulkan-v1",
    .init = init,
    .wrap_fbo = wrap,
    .done_frame = done,
    .destroy = destroy,
};
