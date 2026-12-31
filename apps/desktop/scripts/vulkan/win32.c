// SPDX-License-Identifier: LGPL-2.1-or-later
// libmpv renders directly into the one broker-owned NT texture. The worker
// never creates a window or exports a resource to the host. Key 0 belongs to
// the producer and key 1 to the presentation or effects consumer.
#include "openplayer-offscreen.h"
#include <dxgiformat.h>
#include <libavutil/uuid.h>

// Presence marker only. This does not indicate driver support, which must
// be probed on the actual device inside the isolated playback process.
__declspec(dllexport) void openplayer_vulkan_win32_v1(void) {}

struct selection {
    uint8_t luid[VK_LUID_SIZE];
    char uuid[37];
};

struct frame {
    uint32_t width, height, format, status;
    HANDLE handle; // borrowed, non-NULL only for a new grant
};

struct target {
    VkImage image;
    VkDeviceMemory memory;
    pl_tex texture;
    VkFormat format;
    uint32_t width, height;
};

struct offscreen {
    struct mpvk_ctx vk;
    struct ra_tex wrapped;
    struct target target;
    struct frame *pending;
    VkQueue queue;
    VkSemaphore acquired, ready;
    VkFence released;
};

static VkPhysicalDeviceIDProperties identity(VkPhysicalDevice gpu)
{
    VkPhysicalDeviceIDProperties id = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ID_PROPERTIES,
    };
    VkPhysicalDeviceProperties2 props = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2, .pNext = &id,
    };
    vkGetPhysicalDeviceProperties2(gpu, &props);
    id.deviceLUIDValid &= props.properties.apiVersion >= VK_API_VERSION_1_2 &&
                          props.properties.deviceType != VK_PHYSICAL_DEVICE_TYPE_CPU;
    return id;
}

// DXGI and Vulkan may enumerate identical cards in different orders. Select
// the physical device by LUID, ask mpv for its UUID, then verify the result.
static bool select_device(VkInstance instance, const void *luid, char uuid[37])
{
    VkPhysicalDevice devices[64];
    uint32_t count = MP_ARRAY_SIZE(devices);
    if (!luid || vkEnumeratePhysicalDevices(instance, &count, devices) != VK_SUCCESS)
        return false;
    for (uint32_t i = 0; i < count; ++i) {
        VkPhysicalDeviceIDProperties id = identity(devices[i]);
        if (id.deviceLUIDValid && !memcmp(id.deviceLUID, luid, VK_LUID_SIZE)) {
            av_uuid_unparse(id.deviceUUID, uuid);
            return true;
        }
    }
    return false;
}

static int init(struct libmpv_gpu_context *ctx, mpv_render_param *params)
{
    struct offscreen *p = ctx->priv = talloc_zero(NULL, struct offscreen);
    struct selection *requested = get_mpv_render_param(params, DEVICE_PARAM, NULL);
    if (!open_instance(ctx, &p->vk) ||
        !requested || !select_device(p->vk.vkinst->instance, requested->luid, requested->uuid))
        return MPV_ERROR_UNSUPPORTED;
    struct vulkan_opts *config = mp_get_config_group(p, ctx->global, &vulkan_conf);
    struct vulkan_opts opts = *config;
    opts.device = requested->uuid;
    // The external image has exclusive ownership. Submit all its operations
    // on one graphics family, including the acquire and release operations.
    opts.async_compute = opts.async_transfer = false;
    opts.queue_count = 1;
    if (!open_device(ctx, &p->vk, &opts))
        return MPV_ERROR_UNSUPPORTED;
    pl_vulkan vk = p->vk.vulkan;
    VkPhysicalDeviceIDProperties id = identity(vk->phys_device);
    if (!id.deviceLUIDValid || memcmp(id.deviceLUID, requested->luid, VK_LUID_SIZE))
        return MPV_ERROR_UNSUPPORTED;
    bool keyed = false;
    for (int i = 0; i < vk->num_extensions; ++i)
        keyed |= !strcmp(vk->extensions[i], VK_KHR_WIN32_KEYED_MUTEX_EXTENSION_NAME);
    if (!keyed || !vkGetDeviceProcAddr(vk->device, "vkGetMemoryWin32HandlePropertiesKHR"))
        return MPV_ERROR_UNSUPPORTED;
    // libplacebo can enable internally synchronized queues. Queue retrieval
    // must use exactly the same flags as device creation.
    VkDeviceQueueInfo2 queue_info = {
        .sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_INFO_2,
        .queueFamilyIndex = vk->queue_graphics.index,
        .flags = vk->queue_graphics.flags,
    };
    vkGetDeviceQueue2(vk->device, &queue_info, &p->queue);
    if (!p->queue)
        return MPV_ERROR_UNSUPPORTED;
    VkSemaphoreCreateInfo sem = {.sType = VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO};
    VkFenceCreateInfo fence = {.sType = VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
    VkSemaphore semaphore;
    VkFence released;
    if (vkCreateSemaphore(vk->device, &sem, NULL, &semaphore))
        return MPV_ERROR_UNSUPPORTED;
    p->acquired = semaphore;
    if (vkCreateSemaphore(vk->device, &sem, NULL, &semaphore))
        return MPV_ERROR_UNSUPPORTED;
    p->ready = semaphore;
    if (vkCreateFence(vk->device, &fence, NULL, &released))
        return MPV_ERROR_UNSUPPORTED;
    p->released = released;
    return 0;
}

static void retire(pl_vulkan vk, struct target *t)
{
    if (t->texture)
        pl_tex_destroy(vk->gpu, &t->texture);
    if (t->image) {
        pl_gpu_finish(vk->gpu);
        vkDestroyImage(vk->device, t->image, NULL);
    }
    vkFreeMemory(vk->device, t->memory, NULL);
    *t = (struct target){0};
}

static VkFormat target_format(uint32_t format)
{
    switch (format) {
    case DXGI_FORMAT_B8G8R8A8_UNORM:     return VK_FORMAT_B8G8R8A8_UNORM;
    case DXGI_FORMAT_R8G8B8A8_UNORM:     return VK_FORMAT_R8G8B8A8_UNORM;
    case DXGI_FORMAT_R10G10B10A2_UNORM:  return VK_FORMAT_A2B10G10R10_UNORM_PACK32;
    case DXGI_FORMAT_R16G16B16A16_FLOAT: return VK_FORMAT_R16G16B16A16_SFLOAT;
    default:                             return VK_FORMAT_UNDEFINED;
    }
}

static bool import_texture(pl_vulkan vk, const struct frame *f, struct target *t)
{
    const VkExternalMemoryHandleTypeFlagBits kind =
        VK_EXTERNAL_MEMORY_HANDLE_TYPE_D3D11_TEXTURE_BIT;
    const VkImageUsageFlags usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT |
                                    VK_IMAGE_USAGE_TRANSFER_DST_BIT;
    VkFormat format = target_format(f->format);
    if (!format)
        return false;
    if (!f->handle)
        return t->texture && t->format == format && t->width == f->width && t->height == f->height;

    retire(vk, t);
    VkPhysicalDeviceExternalImageFormatInfo external = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_IMAGE_FORMAT_INFO,
        .handleType = kind,
    };
    VkPhysicalDeviceImageFormatInfo2 query = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_IMAGE_FORMAT_INFO_2,
        .pNext = &external, .format = format, .type = VK_IMAGE_TYPE_2D,
        .tiling = VK_IMAGE_TILING_OPTIMAL, .usage = usage,
    };
    VkExternalImageFormatProperties caps = {
        .sType = VK_STRUCTURE_TYPE_EXTERNAL_IMAGE_FORMAT_PROPERTIES,
    };
    VkImageFormatProperties2 props = {
        .sType = VK_STRUCTURE_TYPE_IMAGE_FORMAT_PROPERTIES_2, .pNext = &caps,
    };
    if (vkGetPhysicalDeviceImageFormatProperties2(vk->phys_device, &query, &props) ||
        !(caps.externalMemoryProperties.externalMemoryFeatures &
          VK_EXTERNAL_MEMORY_FEATURE_IMPORTABLE_BIT) ||
        f->width > props.imageFormatProperties.maxExtent.width ||
        f->height > props.imageFormatProperties.maxExtent.height)
        return false;

    VkExternalMemoryImageCreateInfo shared = {
        .sType = VK_STRUCTURE_TYPE_EXTERNAL_MEMORY_IMAGE_CREATE_INFO,
        .handleTypes = kind,
    };
    VkImageCreateInfo image = {
        .sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, .pNext = &shared,
        .imageType = VK_IMAGE_TYPE_2D, .format = format,
        .extent = {f->width, f->height, 1}, .mipLevels = 1, .arrayLayers = 1,
        .samples = VK_SAMPLE_COUNT_1_BIT, .tiling = VK_IMAGE_TILING_OPTIMAL,
        .usage = usage, .sharingMode = VK_SHARING_MODE_EXCLUSIVE,
    };
    VkImage image_handle;
    if (vkCreateImage(vk->device, &image, NULL, &image_handle))
        return false;
    t->image = image_handle;
    VkMemoryRequirements req;
    vkGetImageMemoryRequirements(vk->device, t->image, &req);
    VkMemoryWin32HandlePropertiesKHR types = {
        .sType = VK_STRUCTURE_TYPE_MEMORY_WIN32_HANDLE_PROPERTIES_KHR,
    };
    PFN_vkGetMemoryWin32HandlePropertiesKHR get_types =
        (PFN_vkGetMemoryWin32HandlePropertiesKHR)
        vkGetDeviceProcAddr(vk->device, "vkGetMemoryWin32HandlePropertiesKHR");
    if (!get_types || get_types(vk->device, kind, f->handle, &types))
        return false;
    uint32_t bits = req.memoryTypeBits & types.memoryTypeBits;
    if (!bits)
        return false;
    VkMemoryDedicatedAllocateInfo dedicated = {
        .sType = VK_STRUCTURE_TYPE_MEMORY_DEDICATED_ALLOCATE_INFO, .image = t->image,
    };
    VkImportMemoryWin32HandleInfoKHR grant = {
        .sType = VK_STRUCTURE_TYPE_IMPORT_MEMORY_WIN32_HANDLE_INFO_KHR,
        .pNext = &dedicated, .handleType = kind, .handle = f->handle,
    };
    VkMemoryAllocateInfo alloc = {
        .sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO, .pNext = &grant,
        .allocationSize = req.size, .memoryTypeIndex = __builtin_ctz(bits),
    };
    VkDeviceMemory memory;
    if (vkAllocateMemory(vk->device, &alloc, NULL, &memory))
        return false;
    t->memory = memory;
    if (vkBindImageMemory(vk->device, t->image, t->memory, 0))
        return false;
    t->format = format;
    t->width = f->width;
    t->height = f->height;
    t->texture = pl_vulkan_wrap(vk->gpu, pl_vulkan_wrap_params(
        .image = t->image, .width = t->width, .height = t->height,
        .format = format, .usage = usage));
    return t->texture != NULL;
}

// Keyed mutex operations bracket libplacebo's queue submissions. Do not
// acquire them through a second D3D11 device on behalf of Vulkan.
static bool transfer(struct offscreen *p, bool acquire)
{
    pl_vulkan vk = p->vk.vulkan;
    const uint64_t read = 1, write = 0;
    const uint32_t timeout = 750;
    VkWin32KeyedMutexAcquireReleaseInfoKHR mutex = {
        .sType = VK_STRUCTURE_TYPE_WIN32_KEYED_MUTEX_ACQUIRE_RELEASE_INFO_KHR,
        .acquireCount = acquire, .pAcquireSyncs = &p->target.memory,
        .pAcquireKeys = &write, .pAcquireTimeouts = &timeout,
        .releaseCount = !acquire, .pReleaseSyncs = &p->target.memory,
        .pReleaseKeys = &read,
    };
    VkPipelineStageFlags stage = VK_PIPELINE_STAGE_ALL_COMMANDS_BIT;
    VkSubmitInfo submit = {
        .sType = VK_STRUCTURE_TYPE_SUBMIT_INFO, .pNext = &mutex,
        .waitSemaphoreCount = !acquire, .pWaitSemaphores = &p->ready,
        .pWaitDstStageMask = &stage,
        .signalSemaphoreCount = acquire, .pSignalSemaphores = &p->acquired,
    };
    vk->lock_queue(vk, vk->queue_graphics.index, 0);
    VkResult result = vkQueueSubmit(p->queue, 1, &submit,
                                    acquire ? VK_NULL_HANDLE : p->released);
    vk->unlock_queue(vk, vk->queue_graphics.index, 0);
    if (result || acquire)
        return result == VK_SUCCESS;
    return !vkWaitForFences(vk->device, 1, &p->released, true, 1000000000) &&
           !vkResetFences(vk->device, 1, &p->released);
}

static int wrap(struct libmpv_gpu_context *ctx, mpv_render_param *params,
                struct ra_tex **out)
{
    struct offscreen *p = ctx->priv;
    struct frame *f = get_mpv_render_param(params, TARGET_PARAM, NULL);
    if (!f || !valid_size(f->width, f->height))
        return MPV_ERROR_INVALID_PARAMETER;
    // mpv may wrap twice: once for size, then once for the actual render.
    if (!f->status) {
        if (!import_texture(p->vk.vulkan, f, &p->target) ||
            !mppl_wrap_tex(ctx->ra_ctx->ra, p->target.texture, &p->wrapped) ||
            !transfer(p, true))
            return MPV_ERROR_UNSUPPORTED;
        pl_vulkan_release_ex(p->vk.gpu, pl_vulkan_release_params(
            .tex = p->target.texture, .layout = VK_IMAGE_LAYOUT_UNDEFINED,
            .qf = VK_QUEUE_FAMILY_EXTERNAL, .semaphore = {.sem = p->acquired}));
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
    if (!f || !pl_vulkan_hold_ex(p->vk.gpu, pl_vulkan_hold_params(
            .tex = p->target.texture, .layout = VK_IMAGE_LAYOUT_GENERAL,
            .qf = VK_QUEUE_FAMILY_EXTERNAL, .semaphore = {.sem = p->ready})))
        return;
    pl_gpu_flush(p->vk.gpu);
    if (!pl_gpu_is_failed(p->vk.gpu) && transfer(p, false))
        f->status = 2;
}

static void destroy(struct libmpv_gpu_context *ctx)
{
    struct offscreen *p = ctx->priv;
    if (!p)
        return;
    if (p->vk.vulkan) {
        pl_vulkan vk = p->vk.vulkan;
        pl_gpu_finish(vk->gpu);
        retire(vk, &p->target);
        vkDestroySemaphore(vk->device, p->acquired, NULL);
        vkDestroySemaphore(vk->device, p->ready, NULL);
        vkDestroyFence(vk->device, p->released, NULL);
    }
    close_device(ctx, &p->vk);
}

const struct libmpv_gpu_context_fns openplayer_vk = {
    .api_name = "openplayer-vulkan-win32-v1",
    .init = init,
    .wrap_fbo = wrap,
    .done_frame = done,
    .destroy = destroy,
};
