use blade_graphics::{VideoDevice, VideoFrame, VideoFrameSync, VideoHandles, VideoImageState};
use ffmpeg_sys_next as ff;
use std::{ffi::c_int, ptr, sync::Arc};

extern "C" {
    fn kanto_vulkan_decode_device(
        handles: *const VideoHandles,
        interop: c_int,
        device: *mut *mut ff::AVBufferRef,
    ) -> c_int;
    fn kanto_vulkan_nv12_images(
        frame: *const ff::AVFrame,
        coded_size: *mut u32,
        images: *mut u64,
    ) -> c_int;
    fn kanto_vulkan_cuda_pool(
        device: *mut ff::AVBufferRef,
        width: c_int,
        height: c_int,
        pool: *mut *mut ff::AVBufferRef,
    ) -> c_int;
    fn kanto_vulkan_wait_cuda_copy(frame: *const ff::AVFrame) -> c_int;
    fn kanto_vulkan_lock_frame(frame: *const ff::AVFrame, state: *mut VideoImageState);
    fn kanto_vulkan_unlock_frame(frame: *const ff::AVFrame, submitted: c_int);
}

pub(super) fn open_device(
    device: &VideoDevice,
    interop: bool,
) -> Result<*mut ff::AVBufferRef, c_int> {
    let mut context = ptr::null_mut();
    let status = unsafe {
        kanto_vulkan_decode_device(&device.handles(), c_int::from(interop), &mut context)
    };
    if status < 0 {
        Err(status)
    } else {
        Ok(context)
    }
}

struct Decoded(*mut ff::AVFrame);

// The AVFrame is immutable. FFmpeg's refcounts and Vulkan frame lock guard the shared data.
unsafe impl Send for Decoded {}
unsafe impl Sync for Decoded {}

unsafe impl VideoFrameSync for Decoded {
    fn lock(&self) -> [VideoImageState; 2] {
        let mut state = std::array::from_fn(|_| VideoImageState::default());
        unsafe { kanto_vulkan_lock_frame(self.0, state.as_mut_ptr()) };
        state
    }

    fn unlock(&self, submitted: bool) {
        unsafe { kanto_vulkan_unlock_frame(self.0, c_int::from(submitted)) };
    }
}

impl Drop for Decoded {
    fn drop(&mut self) {
        unsafe { ff::av_frame_free(&mut self.0) };
    }
}

pub(super) unsafe fn picture(
    device: &VideoDevice,
    frame: *const ff::AVFrame,
    width: u32,
    height: u32,
) -> Result<Arc<VideoFrame>, String> {
    let frame = ff::av_frame_clone(frame);
    if frame.is_null() {
        return Err("out of memory retaining the Vulkan Video picture".into());
    }
    make_picture(device, Decoded(frame), width, height)
}

unsafe fn make_picture(
    device: &VideoDevice,
    frame: Decoded,
    width: u32,
    height: u32,
) -> Result<Arc<VideoFrame>, String> {
    let mut coded_size = [0; 2];
    let mut images = [0; 2];
    if kanto_vulkan_nv12_images(frame.0, coded_size.as_mut_ptr(), images.as_mut_ptr()) == 0
        || coded_size[0] < width
        || coded_size[1] < height
    {
        return Err("FFmpeg did not produce a sampleable Vulkan NV12 image".into());
    }
    VideoFrame::new(
        device.clone(),
        images,
        width,
        height,
        coded_size,
        Box::new(frame),
    )
    .map_err(|error| format!("creating Vulkan Video plane views: {error}"))
}

/// A pool of renderer-owned Vulkan images CUDA can copy into without CPU readback.
pub(super) struct CudaInterop {
    context: *mut ff::AVBufferRef,
    pool: *mut ff::AVBufferRef,
    size: (c_int, c_int),
    pub device: VideoDevice,
}

impl CudaInterop {
    pub fn open(device: &VideoDevice) -> Result<(Self, *mut ff::AVBufferRef), String> {
        let context = open_device(device, true).map_err(super::vaapi::error)?;
        let interop = Self {
            context,
            pool: ptr::null_mut(),
            size: (0, 0),
            device: device.clone(),
        };
        let mut cuda = ptr::null_mut();
        let status = unsafe {
            // Match by UUID; device 0 need not be the renderer's GPU.
            ff::av_hwdevice_ctx_create_derived(
                &mut cuda,
                ff::AVHWDeviceType::AV_HWDEVICE_TYPE_CUDA,
                context,
                0,
            )
        };
        check(status)?;
        Ok((interop, cuda))
    }

    pub unsafe fn copy(&mut self, source: *const ff::AVFrame) -> Result<Arc<VideoFrame>, String> {
        let size = ((*source).width, (*source).height);
        if self.size != size {
            let mut pool = ptr::null_mut();
            check(kanto_vulkan_cuda_pool(
                self.context,
                size.0,
                size.1,
                &mut pool,
            ))?;
            ff::av_buffer_unref(&mut self.pool);
            self.pool = pool;
            self.size = size;
        }
        let picture = Decoded(ff::av_frame_alloc());
        if picture.0.is_null() {
            return Err("out of memory allocating a Vulkan picture".into());
        }
        check(ff::av_hwframe_get_buffer(self.pool, picture.0, 0))?;
        check(ff::av_hwframe_transfer_data(picture.0, source, 0))?;
        check(kanto_vulkan_wait_cuda_copy(picture.0))?;
        make_picture(&self.device, picture, size.0 as u32, size.1 as u32)
    }
}

impl Drop for CudaInterop {
    fn drop(&mut self) {
        unsafe {
            ff::av_buffer_unref(&mut self.pool);
            ff::av_buffer_unref(&mut self.context);
        }
    }
}

fn check(status: c_int) -> Result<(), String> {
    if status < 0 {
        Err(super::vaapi::error(status))
    } else {
        Ok(())
    }
}
