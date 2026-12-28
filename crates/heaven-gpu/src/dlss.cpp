// The smallest possible bridge to DLSS Ray Reconstruction. Its helpers are C++ headers, so Rust cannot call them itself.
#include <cstring>
#include <string>
#include <vulkan/vulkan.h>
#include <nvsdk_ngx_vk.h>
#include <nvsdk_ngx_helpers_vk.h>
#include <nvsdk_ngx_helpers_dlssd_vk.h>

struct HeavenPicture {
    VkImageView view;
    VkImage image;
    uint32_t format, width, height, written;
};

struct HeavenEval {
    HeavenPicture color, output, depth, motion, diffuse, specular, normal, distance, scatter;
    float jitter[2];
    float world_to_view[16], view_to_clip[16];
    float milliseconds;
    uint32_t reset;
};

struct HeavenDlss {
    VkDevice device;
    NVSDK_NGX_Parameter* parameters;
    // One history for each of two cameras.
    NVSDK_NGX_Handle* features[2];
};

static NVSDK_NGX_Resource_VK resource(const HeavenPicture& p) {
    VkImageSubresourceRange range = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1};
    return NVSDK_NGX_Create_ImageView_Resource_VK(p.view, p.image, range, static_cast<VkFormat>(p.format), p.width, p.height, p.written != 0);
}

extern "C" {

HeavenDlss* heaven_dlss_open(VkInstance instance, VkPhysicalDevice physical, VkDevice device, PFN_vkGetInstanceProcAddr gipa, PFN_vkGetDeviceProcAddr gdpa, const char* project_id, const wchar_t* data, const wchar_t* library, uint32_t* error) {
    const wchar_t* paths[] = {library};
    NVSDK_NGX_FeatureCommonInfo info = {};
    info.PathListInfo.Path = paths;
    info.PathListInfo.Length = 1;
    info.LoggingInfo.MinimumLoggingLevel = NVSDK_NGX_LOGGING_LEVEL_OFF;
    NVSDK_NGX_Result result = NVSDK_NGX_VULKAN_Init_with_ProjectID(project_id, NVSDK_NGX_ENGINE_TYPE_CUSTOM, "0.1", data, instance, physical, device, gipa, gdpa, &info, NVSDK_NGX_Version_API);
    if (NVSDK_NGX_FAILED(result)) { *error = result; return nullptr; }
    NVSDK_NGX_Parameter* parameters = nullptr;
    result = NVSDK_NGX_VULKAN_GetCapabilityParameters(&parameters);
    int available = 0;
    if (NVSDK_NGX_SUCCEED(result)) parameters->Get(NVSDK_NGX_Parameter_SuperSamplingDenoising_Available, &available);
    if (!available) {
        int why = 0;
        if (parameters) parameters->Get(NVSDK_NGX_Parameter_SuperSamplingDenoising_FeatureInitResult, &why);
        *error = why ? static_cast<uint32_t>(why) : static_cast<uint32_t>(result);
        NVSDK_NGX_VULKAN_Shutdown1(device);
        return nullptr;
    }
    return new HeavenDlss{device, parameters, {}};
}

void heaven_dlss_drop(HeavenDlss* self, uint32_t which) {
    if (self->features[which]) { NVSDK_NGX_VULKAN_ReleaseFeature(self->features[which]); self->features[which] = nullptr; }
}

uint32_t heaven_dlss_size(HeavenDlss* self, uint32_t which, VkCommandBuffer commands, uint32_t width, uint32_t height, uint32_t out_width, uint32_t out_height, int quality, uint32_t preset) {
    heaven_dlss_drop(self, which);
    for (const char* name : {NVSDK_NGX_Parameter_RayReconstruction_Hint_Render_Preset_DLAA, NVSDK_NGX_Parameter_RayReconstruction_Hint_Render_Preset_Quality, NVSDK_NGX_Parameter_RayReconstruction_Hint_Render_Preset_Balanced, NVSDK_NGX_Parameter_RayReconstruction_Hint_Render_Preset_Performance, NVSDK_NGX_Parameter_RayReconstruction_Hint_Render_Preset_UltraPerformance})
        self->parameters->Set(name, preset);
    NVSDK_NGX_DLSSD_Create_Params create = {};
    create.InDenoiseMode = NVSDK_NGX_DLSS_Denoise_Mode_DLUnified;
    create.InRoughnessMode = NVSDK_NGX_DLSS_Roughness_Mode_Packed;
    create.InUseHWDepth = NVSDK_NGX_DLSS_Depth_Type_Linear;
    create.InWidth = width;
    create.InHeight = height;
    create.InTargetWidth = out_width;
    create.InTargetHeight = out_height;
    create.InPerfQualityValue = static_cast<NVSDK_NGX_PerfQuality_Value>(quality);
    create.InFeatureCreateFlags = NVSDK_NGX_DLSS_Feature_Flags_IsHDR | NVSDK_NGX_DLSS_Feature_Flags_MVLowRes;
    return NGX_VULKAN_CREATE_DLSSD_EXT1(self->device, commands, 1, 1, &self->features[which], self->parameters, &create);
}

uint32_t heaven_dlss_run(HeavenDlss* self, uint32_t which, VkCommandBuffer commands, const HeavenEval* it) {
    NVSDK_NGX_Resource_VK color = resource(it->color), output = resource(it->output), depth = resource(it->depth), motion = resource(it->motion), diffuse = resource(it->diffuse), specular = resource(it->specular), normal = resource(it->normal), distance = resource(it->distance), scatter = resource(it->scatter);
    float world_to_view[16], view_to_clip[16];
    std::memcpy(world_to_view, it->world_to_view, sizeof world_to_view);
    std::memcpy(view_to_clip, it->view_to_clip, sizeof view_to_clip);
    NVSDK_NGX_VK_DLSSD_Eval_Params eval = {};
    eval.pInDiffuseAlbedo = &diffuse;
    eval.pInSpecularAlbedo = &specular;
    eval.pInNormals = &normal;
    eval.pInColor = &color;
    eval.pInOutput = &output;
    eval.pInDepth = &depth;
    eval.pInMotionVectors = &motion;
    eval.pInSpecularHitDistance = &distance;
    if (it->scatter.view) eval.pInScreenSpaceSubsurfaceScatteringGuide = &scatter;
    eval.InJitterOffsetX = it->jitter[0];
    eval.InJitterOffsetY = it->jitter[1];
    eval.InRenderSubrectDimensions = {it->color.width, it->color.height};
    eval.InReset = static_cast<int>(it->reset);
    eval.InMVScaleX = 1;
    eval.InMVScaleY = 1;
    eval.InPreExposure = 1;
    eval.InExposureScale = 1;
    eval.InFrameTimeDeltaInMsec = it->milliseconds;
    eval.pInWorldToViewMatrix = world_to_view;
    eval.pInViewToClipMatrix = view_to_clip;
    return NGX_VULKAN_EVALUATE_DLSSD_EXT(commands, self->features[which], self->parameters, &eval);
}

void heaven_dlss_close(HeavenDlss* self) {
    for (uint32_t which = 0; which < 2; which++) heaven_dlss_drop(self, which);
    NVSDK_NGX_VULKAN_DestroyParameters(self->parameters);
    NVSDK_NGX_VULKAN_Shutdown1(self->device);
    delete self;
}

}
