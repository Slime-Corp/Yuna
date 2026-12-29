//! Copies of a frame's pixels, given to the GPU after it and waited for by whoever wants them: into
//! memory the processor reads ([`Readback`]), or into a client's dmabuf ([`DmabufTarget`]).

#![expect(unsafe_code, reason = "every call of Vulkan's is unsafe")]

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ash::vk;
use yuna_types::{DeviceId, PixelRect};

use crate::canvas::Commands;
use crate::dmabuf::{Dmabuf, ImportedTo};
use crate::error::RenderError;
use crate::gpu::{Gpu, HostBuffer, Image, WHOLE_IMAGE};
use crate::textures::PIXEL;

/// Touch each 4 KiB page, including both ends when the start is unaligned.
const PAGE: usize = 4_096;

/// The one layer of every image here, to copy.
const LAYER: vk::ImageSubresourceLayers = vk::ImageSubresourceLayers {
    aspect_mask: vk::ImageAspectFlags::COLOR,
    mip_level: 0,
    base_array_layer: 0,
    layer_count: 1,
};

/// What of an image `part` is, which lies within its sides, far below 31 bits.
fn offset_and_extent(part: PixelRect) -> (vk::Offset3D, vk::Extent3D) {
    (
        vk::Offset3D {
            x: part.x as i32,
            y: part.y as i32,
            z: 0,
        },
        vk::Extent3D {
            width: part.width,
            height: part.height,
            depth: 1,
        },
    )
}

/// The commands of one copy at a time, and the submission of the last.
struct Copying {
    gpu: Arc<Gpu>,
    commands: Commands,
    submission: u64,
    /// Whether the last copy was seen done: what it wrote stays, whatever becomes of the device.
    seen_done: AtomicBool,
}

impl Copying {
    fn new(gpu: &Arc<Gpu>) -> Result<Copying, RenderError> {
        Ok(Copying {
            gpu: Arc::clone(gpu),
            commands: Commands::new(gpu)?,
            submission: 0,
            seen_done: AtomicBool::new(true),
        })
    }

    /// Whether the last copy is done.
    fn is_done(&self) -> Result<bool, RenderError> {
        if !self.seen_done.load(Ordering::Relaxed) {
            let done = self.gpu.done()? >= self.submission;
            self.seen_done.store(done, Ordering::Relaxed);
            return Ok(done);
        }
        Ok(true)
    }

    /// Gives `gpu` what `record` records, as `submission`; refused while the last copy goes on.
    fn give(
        &mut self,
        gpu: &Arc<Gpu>,
        submission: u64,
        record: impl FnOnce(&ash::Device, vk::CommandBuffer),
    ) -> Result<(), RenderError> {
        if !Arc::ptr_eq(&self.gpu, gpu) {
            return Err(RenderError::Foreign);
        }
        if !self.is_done()? {
            return Err(RenderError::Busy);
        }
        record(&gpu.device, self.commands.begin()?);
        self.commands.submit(submission)?;
        self.submission = submission;
        self.seen_done.store(false, Ordering::Relaxed);
        Ok(())
    }

    /// Whether what the last copy uses may be destroyed; waits for it.
    fn is_over(&self) -> bool {
        self.gpu.finished_with(self.submission)
    }
}

/// Memory a frame's pixels are copied to ([`Renderer::copy`](crate::Renderer::copy)), for the
/// processor to read on any thread. Dropped before its copy is done, it waits for it.
pub struct Readback {
    /// None once let go.
    held: Option<(Copying, HostBuffer)>,
    /// The bytes its last copy fills.
    filled: usize,
}

impl fmt::Debug for Readback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Readback")
            .field("filled", &self.filled)
            .finish_non_exhaustive()
    }
}

impl Readback {
    pub(crate) fn new(gpu: &Arc<Gpu>, bytes: usize) -> Result<Readback, RenderError> {
        // Vulkan makes no buffer of no byte.
        let mut buffer =
            HostBuffer::new(gpu, bytes.max(1), vk::BufferUsageFlags::TRANSFER_DST, true)?;
        if gpu.id == DeviceId::Processor {
            // On the processor, memory from the OS is cleared on its first touch: touching a byte
            // of each page here keeps those page faults off the queue that draws frames.
            let bytes = buffer.bytes_mut();
            for byte in bytes.iter_mut().step_by(PAGE) {
                *byte = 0;
            }
            if let Some(last) = bytes.last_mut() {
                *last = 0;
            }
        }
        Ok(Readback {
            held: Some((Copying::new(gpu)?, buffer)),
            filled: 0,
        })
    }

    /// The bytes it can hold.
    pub fn size(&self) -> usize {
        self.held.as_ref().map_or(0, |(_, buffer)| buffer.size)
    }

    /// Whether it is memory of `gpu`'s.
    pub(crate) fn is_of(&self, gpu: &Arc<Gpu>) -> bool {
        self.held
            .as_ref()
            .is_some_and(|(copying, _)| Arc::ptr_eq(&copying.gpu, gpu))
    }

    /// Whether it can hold `bytes`.
    pub fn holds(&self, bytes: usize) -> bool {
        self.held
            .as_ref()
            .is_some_and(|(_, buffer)| bytes <= buffer.size)
    }

    /// The pixels of its last copy: row after row from the top, 4 bytes a pixel, blue first in 8
    /// bits, and in 10 a 32-bit number with red lowest. Every pixel is opaque, whatever its alpha
    /// says: a pixel copied keeps what its client left there. [`RenderError::Busy`] before the copy
    /// is done; once they were given, they are given again even if the device is lost since.
    pub fn pixels(&self) -> Result<&[u8], RenderError> {
        let (copying, buffer) = self.held.as_ref().ok_or(RenderError::DeviceLost)?;
        if !copying.is_done()? {
            return Err(RenderError::Busy);
        }
        Ok(buffer.bytes().get(..self.filled).unwrap_or_default())
    }

    /// Gives `gpu` a copy of `part` of `image`, left laid out to be copied from, as `submission`.
    pub(crate) fn record(
        &mut self,
        gpu: &Arc<Gpu>,
        image: &Image,
        part: PixelRect,
        submission: u64,
    ) -> Result<(), RenderError> {
        let bytes = part.width as usize * part.height as usize * PIXEL;
        let (copying, buffer) = self.held.as_mut().ok_or(RenderError::DeviceLost)?;
        if bytes > buffer.size {
            return Err(RenderError::BadSize {
                width: part.width,
                height: part.height,
                longest: gpu.longest_side,
            });
        }
        let (offset, extent) = offset_and_extent(part);
        let region = [vk::BufferImageCopy::default()
            .image_subresource(LAYER)
            .image_offset(offset)
            .image_extent(extent)];
        let to_host = [vk::BufferMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::COPY)
            .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::HOST)
            .dst_access_mask(vk::AccessFlags2::HOST_READ)
            .buffer(buffer.handle)
            .size(vk::WHOLE_SIZE)];
        let to_host = vk::DependencyInfo::default().buffer_memory_barriers(&to_host);
        copying.give(gpu, submission, |device, commands| {
            // SAFETY: the commands are being recorded; the image, left laid out to be copied from by
            // its frame, holds `part`, and the buffer its bytes. Both live until this submission is
            // done: the canvas notes it (`Canvas::copied`), and so does this readback.
            unsafe {
                device.cmd_copy_image_to_buffer(
                    commands,
                    image.handle,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    buffer.handle,
                    &region,
                );
                device.cmd_pipeline_barrier2(commands, &to_host);
            }
        })?;
        self.filled = bytes;
        Ok(())
    }
}

impl Drop for Readback {
    fn drop(&mut self) {
        let over = self.held.as_ref().is_none_or(|(copy, _)| copy.is_over());
        if !over {
            // The GPU hangs with them: left allocated, never freed under it.
            std::mem::forget(self.held.take());
        }
    }
}

/// A client's dmabuf frames are copied into
/// ([`Renderer::copy_to_dmabuf`](crate::Renderer::copy_to_dmabuf)). Dropped before its copy is done,
/// it waits for it.
pub struct DmabufTarget {
    /// None once let go.
    held: Option<(Copying, Image)>,
}

impl fmt::Debug for DmabufTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DmabufTarget").finish_non_exhaustive()
    }
}

impl DmabufTarget {
    pub(crate) fn new(gpu: &Arc<Gpu>, dmabuf: &Dmabuf<'_>) -> Result<DmabufTarget, RenderError> {
        let image = gpu
            .importer
            .as_ref()
            .ok_or(RenderError::Refused("the device imports none"))?
            .import(gpu, dmabuf, ImportedTo::CopyInto)?;
        Ok(DmabufTarget {
            held: Some((Copying::new(gpu)?, image)),
        })
    }

    /// Gives `gpu` a copy of `part` of `from`, left laid out to be copied from, as `submission`.
    pub(crate) fn record(
        &mut self,
        gpu: &Arc<Gpu>,
        from: &Image,
        part: PixelRect,
        submission: u64,
    ) -> Result<(), RenderError> {
        let (copying, into) = self.held.as_mut().ok_or(RenderError::DeviceLost)?;
        if (part.width, part.height) != (into.width, into.height) {
            return Err(RenderError::BadSize {
                width: part.width,
                height: part.height,
                longest: into.width.max(into.height),
            });
        }
        if from.format != into.format {
            return Err(RenderError::Refused("its format is not the frame's"));
        }
        let (offset, extent) = offset_and_extent(part);
        let region = [vk::ImageCopy::default()
            .src_subresource(LAYER)
            .src_offset(offset)
            .dst_subresource(LAYER)
            .extent(extent)];
        // Every pixel is written: what its client left there is not kept, nor waited for.
        let take = [vk::ImageMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::COPY)
            .dst_stage_mask(vk::PipelineStageFlags2::COPY)
            .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .old_layout(vk::ImageLayout::UNDEFINED)
            .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .image(into.handle)
            .subresource_range(WHOLE_IMAGE)];
        let give_back = [vk::ImageMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::COPY)
            .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .src_queue_family_index(gpu.queue_family)
            .dst_queue_family_index(vk::QUEUE_FAMILY_FOREIGN_EXT)
            .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .new_layout(vk::ImageLayout::GENERAL)
            .image(into.handle)
            .subresource_range(WHOLE_IMAGE)];
        let take = vk::DependencyInfo::default().image_memory_barriers(&take);
        let give_back = vk::DependencyInfo::default().image_memory_barriers(&give_back);
        copying.give(gpu, submission, |device, commands| {
            // SAFETY: as in `Readback::record`; both images are of one format, the part lies within
            // the first and covers the second, laid out to be copied into just before.
            unsafe {
                device.cmd_pipeline_barrier2(commands, &take);
                device.cmd_copy_image(
                    commands,
                    from.handle,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    into.handle,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &region,
                );
                device.cmd_pipeline_barrier2(commands, &give_back);
            }
        })
    }
}

impl Drop for DmabufTarget {
    fn drop(&mut self) {
        let over = self.held.as_ref().is_none_or(|(copy, _)| copy.is_over());
        if !over {
            // As for a readback.
            std::mem::forget(self.held.take());
        }
    }
}
