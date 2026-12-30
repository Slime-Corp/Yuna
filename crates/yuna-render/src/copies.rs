//! Copies of a frame's pixels, given to the GPU after it and waited for by whoever wants them: into
//! memory the processor reads ([`Readback`]), or into a client's dmabuf ([`DmabufTarget`]).

#![expect(unsafe_code, reason = "every call of Vulkan's is unsafe")]

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ash::vk;
use yuna_types::{DeviceId, PixelRect};

use crate::Frame;
use crate::canvas::{Canvas, Commands};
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

/// A frame laid over a copy of another ([`Renderer::copy`](crate::Renderer::copy)): its pixels take
/// the place of those under them, whatever their alpha. What falls outside the copy is left out.
#[derive(Debug)]
pub struct Over<'a> {
    /// What it was drawn into.
    pub canvas: &'a mut Canvas,
    /// The last frame drawn there.
    pub frame: &'a Frame,
    /// Where its top-left corner lies, in the pixels of the frame copied.
    pub at: (u32, u32),
}

/// What of one image goes where in a copy.
#[derive(Clone, Copy)]
pub(crate) struct Piece<'a> {
    pub image: &'a Image,
    /// The part of `image`.
    pub part: PixelRect,
    /// Where its corner goes in the copy.
    pub to: (u32, u32),
}

/// The pieces of a copy: the first covers it, the second lies over the first.
#[derive(Clone, Copy)]
pub(crate) struct Pieces<'a> {
    pub under: Piece<'a>,
    pub over: Option<Piece<'a>>,
}

impl<'a> Pieces<'a> {
    fn iter(self) -> impl Iterator<Item = Piece<'a>> {
        [Some(self.under), self.over].into_iter().flatten()
    }
}

/// What a piece of a copy waits for: the one before it written.
fn after_the_last_piece() -> [vk::MemoryBarrier2<'static>; 1] {
    [vk::MemoryBarrier2::default()
        .src_stage_mask(vk::PipelineStageFlags2::COPY)
        .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
        .dst_stage_mask(vk::PipelineStageFlags2::COPY)
        .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)]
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

    /// Gives `gpu` a copy of `pieces`, whose images are left laid out to be copied from, as
    /// `submission`.
    pub(crate) fn record(
        &mut self,
        gpu: &Arc<Gpu>,
        pieces: Pieces<'_>,
        submission: u64,
    ) -> Result<(), RenderError> {
        let part = pieces.under.part;
        let bytes = part.width as usize * part.height as usize * PIXEL;
        let (copying, buffer) = self.held.as_mut().ok_or(RenderError::DeviceLost)?;
        if bytes > buffer.size {
            return Err(RenderError::BadSize {
                width: part.width,
                height: part.height,
                longest: gpu.longest_side,
            });
        }
        let row = u64::from(part.width);
        let region_of = |piece: Piece<'_>| {
            let (offset, extent) = offset_and_extent(piece.part);
            let before = u64::from(piece.to.1) * row + u64::from(piece.to.0);
            [vk::BufferImageCopy::default()
                .buffer_offset(before * PIXEL as u64)
                .buffer_row_length(part.width)
                .image_subresource(LAYER)
                .image_offset(offset)
                .image_extent(extent)]
        };
        let to_host = [vk::BufferMemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::COPY)
            .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::HOST)
            .dst_access_mask(vk::AccessFlags2::HOST_READ)
            .buffer(buffer.handle)
            .size(vk::WHOLE_SIZE)];
        let to_host = vk::DependencyInfo::default().buffer_memory_barriers(&to_host);
        let after_last = after_the_last_piece();
        let after_last = vk::DependencyInfo::default().memory_barriers(&after_last);
        copying.give(gpu, submission, |device, commands| {
            // SAFETY: the commands are being recorded; each image, left laid out to be copied from by
            // its frame, holds its piece, and the buffer the bytes of the first, which the second
            // lies within. All live until this submission is done: the canvases note it
            // (`Canvas::copied`), and so does this readback.
            unsafe {
                for (before, piece) in pieces.iter().enumerate() {
                    if before > 0 {
                        device.cmd_pipeline_barrier2(commands, &after_last);
                    }
                    device.cmd_copy_image_to_buffer(
                        commands,
                        piece.image.handle,
                        vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                        buffer.handle,
                        &region_of(piece),
                    );
                }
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

    /// Gives `gpu` a copy of `pieces`, whose images are left laid out to be copied from, as
    /// `submission`.
    pub(crate) fn record(
        &mut self,
        gpu: &Arc<Gpu>,
        pieces: Pieces<'_>,
        submission: u64,
    ) -> Result<(), RenderError> {
        let part = pieces.under.part;
        let (copying, into) = self.held.as_mut().ok_or(RenderError::DeviceLost)?;
        if (part.width, part.height) != (into.width, into.height) {
            return Err(RenderError::BadSize {
                width: part.width,
                height: part.height,
                longest: into.width.max(into.height),
            });
        }
        if pieces.iter().any(|piece| piece.image.format != into.format) {
            return Err(RenderError::Refused("its format is not the frame's"));
        }
        let region_of = |piece: Piece<'_>| {
            let (offset, extent) = offset_and_extent(piece.part);
            [vk::ImageCopy::default()
                .src_subresource(LAYER)
                .src_offset(offset)
                .dst_subresource(LAYER)
                .dst_offset(vk::Offset3D {
                    x: piece.to.0 as i32,
                    y: piece.to.1 as i32,
                    z: 0,
                })
                .extent(extent)]
        };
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
        let after_last = after_the_last_piece();
        let after_last = vk::DependencyInfo::default().memory_barriers(&after_last);
        copying.give(gpu, submission, |device, commands| {
            // SAFETY: as in `Readback::record`; the images are of one format, the first piece covers
            // the one copied into, which the second lies within, laid out for it just before.
            unsafe {
                device.cmd_pipeline_barrier2(commands, &take);
                for (before, piece) in pieces.iter().enumerate() {
                    if before > 0 {
                        device.cmd_pipeline_barrier2(commands, &after_last);
                    }
                    device.cmd_copy_image(
                        commands,
                        piece.image.handle,
                        vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                        into.handle,
                        vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                        &region_of(piece),
                    );
                }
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
