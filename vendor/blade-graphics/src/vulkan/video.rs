use super::{CommandEncoder, Context, TextureView};
use ash::{vk, vk::Handle};
use std::{
    fmt,
    sync::{Arc, MutexGuard},
};

pub(super) const DECODE_EXTENSIONS: &[&std::ffi::CStr] = &[
    vk::KHR_VIDEO_QUEUE_NAME,
    vk::KHR_VIDEO_DECODE_QUEUE_NAME,
    vk::KHR_VIDEO_DECODE_H264_NAME,
];
pub(super) const CUDA_EXTENSIONS: &[&std::ffi::CStr] = &[
    vk::KHR_EXTERNAL_MEMORY_FD_NAME,
    vk::KHR_EXTERNAL_SEMAPHORE_FD_NAME,
];

pub(super) struct VideoQueues {
    pub decode: Option<u32>,
    pub cuda: bool,
    graphics_flags: vk::QueueFlags,
}

pub(super) unsafe fn video_queues(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    version: u32,
    graphics: u32,
) -> Option<VideoQueues> {
    if version < vk::API_VERSION_1_3
        || instance.get_physical_device_properties(physical).vendor_id != 0x10de
    {
        return None;
    }
    let extensions = instance
        .enumerate_device_extension_properties(physical)
        .ok()?;
    let supports = |names: &[&std::ffi::CStr]| {
        names.iter().all(|name| {
            extensions
                .iter()
                .any(|ext| ext.extension_name_as_c_str().ok() == Some(*name))
        })
    };
    let h264 = supports(DECODE_EXTENSIONS);
    let cuda = supports(CUDA_EXTENSIONS);
    if !h264 && !cuda {
        return None;
    }
    let mut sync = vk::PhysicalDeviceSynchronization2Features::default();
    let mut ycbcr = vk::PhysicalDeviceSamplerYcbcrConversionFeatures::default();
    instance.get_physical_device_features2(
        physical,
        &mut vk::PhysicalDeviceFeatures2::default()
            .push_next(&mut sync)
            .push_next(&mut ycbcr),
    );
    let queues = instance.get_physical_device_queue_family_properties(physical);
    // FFmpeg uses queue 0 of each family. Blade uses a separate graphics queue.
    let graphics_queue = queues[graphics as usize];
    if sync.synchronization2 == 0
        || graphics_queue.queue_count < 2
        || !graphics_queue.queue_flags.contains(vk::QueueFlags::COMPUTE)
    {
        return None;
    }
    let decode = if h264 && ycbcr.sampler_ycbcr_conversion != 0 {
        let mut video = vec![vk::QueueFamilyVideoPropertiesKHR::default(); queues.len()];
        let mut properties: Vec<_> = video
            .iter_mut()
            .map(|p| vk::QueueFamilyProperties2::default().push_next(p))
            .collect();
        instance.get_physical_device_queue_family_properties2(physical, &mut properties);
        queues
            .iter()
            .zip(&video)
            .enumerate()
            .find_map(|(i, (queue, video))| {
                (i != graphics as usize
                    && queue.queue_flags.contains(vk::QueueFlags::VIDEO_DECODE_KHR)
                    && video
                        .video_codec_operations
                        .contains(vk::VideoCodecOperationFlagsKHR::DECODE_H264))
                .then_some(i as u32)
            })
    } else {
        None
    };
    (decode.is_some() || cuda).then_some(VideoQueues {
        decode,
        cuda,
        graphics_flags: graphics_queue.queue_flags | vk::QueueFlags::TRANSFER,
    })
}

#[derive(Clone)]
pub struct VideoDevice(Arc<Context>);

impl fmt::Debug for VideoDevice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("VideoDevice")
            .field(&self.0.device.core.handle())
            .finish()
    }
}

impl PartialEq for VideoDevice {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for VideoDevice {}

#[repr(C)]
pub struct VideoHandles {
    pub get_instance_proc_addr: vk::PFN_vkGetInstanceProcAddr,
    pub instance: u64,
    pub physical_device: u64,
    pub device: u64,
    pub graphics_family: u32,
    pub graphics_flags: u32,
    pub decode_family: u32,
    pub cuda: u32,
}

impl Context {
    pub fn video_device(self: &Arc<Self>) -> Option<VideoDevice> {
        self.video.as_ref().map(|_| VideoDevice(self.clone()))
    }
}

impl VideoDevice {
    pub fn handles(&self) -> VideoHandles {
        let gpu = &self.0;
        let video = gpu.video.as_ref().unwrap();
        VideoHandles {
            get_instance_proc_addr: gpu.entry.static_fn().get_instance_proc_addr,
            instance: gpu.instance.core.handle().as_raw(),
            physical_device: gpu.physical_device.as_raw(),
            device: gpu.device.core.handle().as_raw(),
            graphics_family: gpu.queue_family_index,
            graphics_flags: video.graphics_flags.as_raw(),
            decode_family: video.decode.unwrap_or(u32::MAX),
            cuda: u32::from(video.cuda),
        }
    }

    pub fn supports_decode(&self) -> bool {
        self.0
            .video
            .as_ref()
            .is_some_and(|video| video.decode.is_some())
    }

    pub fn supports_cuda(&self) -> bool {
        self.0.video.as_ref().is_some_and(|video| video.cuda)
    }

    /// Serializes frame access while recording/submitting between the renderer and
    /// decoders, which can each touch multiple reference images in a submission.
    pub fn lock_submission(&self) -> MutexGuard<'_, ()> {
        self.0.video_submission.lock().unwrap()
    }
}

#[repr(C)]
#[derive(Default)]
pub struct VideoImageState {
    pub semaphore: u64,
    pub value: u64,
    pub layout: i32,
}

/// Synchronizes a decoder-owned NV12 image with Blade. The source keeps the image
/// alive and publishes the renderer's layout and timeline value back to the decoder.
///
/// # Safety
/// The implementation must hold the image alive on this device, and preserve the
/// meaning of the Vulkan timeline and layout from `lock` through `unlock`.
pub unsafe trait VideoFrameSync: Send + Sync {
    fn lock(&self) -> [VideoImageState; 2];
    fn unlock(&self, submitted: bool);
}

/// An NV12 Vulkan decode output. The views point into the decoder's own image.
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    images: [vk::Image; 2],
    views: [TextureView; 2],
    coded_size: [u32; 2],
    source: Box<dyn VideoFrameSync>,
    // The source frees FFmpeg's frames before the device can be destroyed.
    device: VideoDevice,
}

impl fmt::Debug for VideoFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VideoFrame")
            .field("images", &self.images)
            .finish_non_exhaustive()
    }
}

impl PartialEq for VideoFrame {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl Eq for VideoFrame {}

impl VideoFrame {
    /// # Safety
    /// `images` names a sampleable 8-bit NV12 image, or an R8 and an RG8 image
    /// when the second handle is nonzero. `source` owns and synchronizes them.
    /// Their coded size includes any padding.
    pub unsafe fn new(
        device: VideoDevice,
        images: [u64; 2],
        width: u32,
        height: u32,
        coded_size: [u32; 2],
        source: Box<dyn VideoFrameSync>,
    ) -> Result<Arc<Self>, vk::Result> {
        let images = images.map(vk::Image::from_raw);
        let split = images[1] != vk::Image::null();
        let make_view = |image, format, aspect| {
            let mut usage =
                vk::ImageViewUsageCreateInfo::default().usage(vk::ImageUsageFlags::SAMPLED);
            let info = vk::ImageViewCreateInfo::default()
                .image(image)
                .view_type(vk::ImageViewType::TYPE_2D)
                .format(format)
                .subresource_range(vk::ImageSubresourceRange {
                    aspect_mask: aspect,
                    level_count: 1,
                    layer_count: 1,
                    ..Default::default()
                })
                .push_next(&mut usage);
            let raw = device.0.device.core.create_image_view(&info, None)?;
            Ok(TextureView {
                raw,
                target_size: [width as u16, height as u16],
                aspects: crate::TexelAspects::COLOR,
            })
        };
        let color = vk::ImageAspectFlags::COLOR;
        let y = make_view(
            images[0],
            vk::Format::R8_UNORM,
            if split {
                color
            } else {
                vk::ImageAspectFlags::PLANE_0
            },
        )?;
        let uv_image = if split { images[1] } else { images[0] };
        let uv = match make_view(
            uv_image,
            vk::Format::R8G8_UNORM,
            if split {
                color
            } else {
                vk::ImageAspectFlags::PLANE_1
            },
        ) {
            Ok(uv) => uv,
            Err(error) => {
                device.0.destroy_texture_view(y);
                return Err(error);
            }
        };
        Ok(Arc::new(Self {
            width,
            height,
            images,
            views: [y, uv],
            coded_size,
            source,
            device,
        }))
    }

    pub fn belongs_to(&self, gpu: &Context) -> bool {
        std::ptr::eq(Arc::as_ptr(&self.device.0), gpu)
    }

    pub fn key(&self) -> u64 {
        self.images[0].as_raw()
    }

    pub fn views(&self) -> [TextureView; 2] {
        self.views
    }

    pub fn uv_scale(&self) -> [f32; 2] {
        [
            self.width as f32 / self.coded_size[0] as f32,
            self.height as f32 / self.coded_size[1] as f32,
        ]
    }

    /// # Safety
    /// The encoder is recording on this device and holds its submission mutex
    /// until the returned guard is committed. Acquire each image once per draw.
    pub unsafe fn acquire(self: &Arc<Self>, encoder: &mut CommandEncoder) -> VideoAccess {
        for (image, state) in self.images.into_iter().zip(self.source.lock()) {
            if image == vk::Image::null() {
                break;
            }
            let from = vk::ImageLayout::from_raw(state.layout);
            encoder
                .video_waits
                .push((vk::Semaphore::from_raw(state.semaphore), state.value));
            if from == vk::ImageLayout::GENERAL {
                continue;
            }
            let barrier = vk::ImageMemoryBarrier::default()
                .old_layout(from)
                .new_layout(vk::ImageLayout::GENERAL)
                .dst_access_mask(vk::AccessFlags::SHADER_READ)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(image)
                .subresource_range(vk::ImageSubresourceRange {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    level_count: 1,
                    layer_count: 1,
                    ..Default::default()
                });
            unsafe {
                encoder.device.core.cmd_pipeline_barrier(
                    encoder.buffers[0].raw,
                    vk::PipelineStageFlags::ALL_COMMANDS,
                    vk::PipelineStageFlags::FRAGMENT_SHADER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &[barrier],
                );
            }
        }
        VideoAccess {
            frame: self.clone(),
            submitted: false,
        }
    }
}

impl Drop for VideoFrame {
    fn drop(&mut self) {
        for view in self.views {
            self.device.0.destroy_texture_view(view);
        }
    }
}

pub struct VideoAccess {
    frame: Arc<VideoFrame>,
    submitted: bool,
}

impl VideoAccess {
    pub fn submitted(mut self) {
        self.submitted = true;
    }
}

impl Drop for VideoAccess {
    fn drop(&mut self) {
        self.frame.source.unlock(self.submitted);
    }
}
