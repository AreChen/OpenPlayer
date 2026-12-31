// SPDX-License-Identifier: LGPL-2.1-or-later
// Built in the pinned libmpv. Only the target and transport differ between
// Linux and Windows. Keep mpv's normal hardware mapping, shaders, OSD and color
// pipeline without giving the media worker a window or a presentation surface.
#pragma once
#include "config.h"
#include "video/out/vulkan/context.h"
#include "video/out/vulkan/utils.h"
#include "options/m_config.h"
#include "video/out/gpu/libmpv_gpu.h"
#include "video/out/placebo/ra_pl.h"
#include "video/out/placebo/utils.h"

extern const struct m_sub_options vulkan_conf;
#define TARGET_PARAM 0x4f50
#define DEVICE_PARAM 0x4f51

static bool open_instance(struct libmpv_gpu_context *ctx, struct mpvk_ctx *vk)
{
    struct ra_ctx *ra = ctx->ra_ctx = talloc_zero(ctx->priv, struct ra_ctx);
    ra->global = ctx->global;
    ra->log = ctx->log;
    vk->pllog = mppl_log_create(ctx->priv, ctx->log);
    if (!vk->pllog)
        return false;
    vk->vkinst = pl_vk_inst_create(vk->pllog, pl_vk_inst_params());
    return vk->vkinst != NULL;
}

static bool open_device(struct libmpv_gpu_context *ctx, struct mpvk_ctx *vk,
                        struct vulkan_opts *opts)
{
    vk->vulkan = mppl_create_vulkan(opts, vk->vkinst, vk->pllog,
                                   VK_NULL_HANDLE, false);
    if (!vk->vulkan)
        return false;
    vk->gpu = vk->vulkan->gpu;
    struct ra_ctx *ra = ctx->ra_ctx;
    ra->ra = ra_create_pl(vk->gpu, ctx->log);
    if (!ra->ra)
        return false;
    ra_add_native_resource(ra->ra, "openplayer-vulkan", vk);
    return true;
}

static bool valid_size(uint32_t w, uint32_t h)
{
    return w && h && w <= 16384 && h <= 16384 &&
           (uint64_t) w * h <= 128 * 1024 * 1024;
}

// The platform target must free its imports before the device.
static void close_device(struct libmpv_gpu_context *ctx, struct mpvk_ctx *vk)
{
    if (ctx->ra_ctx && ctx->ra_ctx->ra)
        ctx->ra_ctx->ra->fns->destroy(ctx->ra_ctx->ra);
    pl_vulkan_destroy(&vk->vulkan);
    mpvk_uninit(vk);
}
