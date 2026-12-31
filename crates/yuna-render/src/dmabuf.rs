//! Clients' buffers in memory the device reads where it lies: which a device imports, and how one is
//! made an image of
//! ([ADR-0210](../../../docs/adr/0210-clients-dmabufs-with-vulkan-imported-while-shown-and-let-go-before-the-frame-that-no-longer-shows-them.md)).

#![expect(unsafe_code, reason = "every call of Vulkan's is unsafe")]

use std::ffi::CStr;
use std::fs::File;
use std::io::{Seek, SeekFrom};
use std::os::fd::{AsRawFd, BorrowedFd, IntoRawFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::sync::Arc;

use ash::{ext, khr, vk};
use drm_fourcc::{DrmFormat, DrmFourcc, DrmModifier};
use yuna_types::DeviceId;

use crate::error::RenderError;
use crate::gpu::{Gpu, Image, Pixels, Use, texture_uses};
use crate::textures::{PIXEL, texture_format};
use crate::video::{VideoFormat, video_format};
use crate::vulkan::{Instance, has_extension};

/// The most planes of memory a buffer has, in `linux-dmabuf` and in Vulkan alike.
const MOST_PLANES: usize = 4;

/// What a device needs to import a dmabuf: all of them, or it imports none.
pub(crate) const EXTENSIONS: [&CStr; 4] = [
    khr::external_memory_fd::NAME,
    ext::external_memory_dma_buf::NAME,
    ext::image_drm_format_modifier::NAME,
    ext::queue_family_foreign::NAME,
];

/// The pixel formats imported: those whose every pixel a texture of the same format would hold, then a
/// video's, which takes one for each of its planes.
const FORMATS: [DrmFourcc; 12] = [
    DrmFourcc::Argb8888,
    DrmFourcc::Xrgb8888,
    DrmFourcc::Abgr8888,
    DrmFourcc::Xbgr8888,
    DrmFourcc::Argb2101010,
    DrmFourcc::Xrgb2101010,
    DrmFourcc::Abgr2101010,
    DrmFourcc::Xbgr2101010,
    DrmFourcc::Abgr16161616f,
    DrmFourcc::Xbgr16161616f,
    DrmFourcc::Nv12,
    DrmFourcc::P010,
];

/// Those a frame is copied into: a canvas's own, in 8 bits, its fourth byte meaning nothing.
const COPIED_INTO: [DrmFourcc; 1] = [DrmFourcc::Xrgb8888];

const DMA_BUF: vk::ExternalMemoryHandleTypeFlags = vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT;

/// A client's image in memory a device reads where it lies, as its client describes it: nothing of
/// it is trusted.
#[derive(Debug, Clone)]
pub struct Dmabuf<'a> {
    /// The device that is to read it.
    pub device: DeviceId,
    /// Its width and height, in pixels.
    pub size: (u32, u32),
    /// Its pixels' format, and the modifier that says how they lie in memory.
    pub format: DrmFormat,
    /// Its planes of memory, in order: those of the modifier.
    pub planes: Vec<DmabufPlane<'a>>,
}

/// A plane of a dmabuf.
#[derive(Debug, Clone, Copy)]
pub struct DmabufPlane<'a> {
    /// The file that names its memory. The renderer keeps the memory, never this descriptor.
    pub file: BorrowedFd<'a>,
    /// Where it starts in the file, in bytes.
    pub offset: u32,
    /// From one row to the next, in bytes.
    pub stride: u32,
}

/// What a device imports, and the calls it takes.
pub(crate) struct Importer {
    calls: khr::external_memory_fd::Device,
    /// What its frames read.
    read: Vec<Importable>,
    /// What a frame is copied into.
    copied_into: Vec<Importable>,
}

/// What a client's buffer is imported for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ImportedTo {
    /// For frames to show it.
    Read,
    /// For a frame's pixels to be copied into it.
    CopyInto,
}

impl ImportedTo {
    /// What its image is made for, and what its format must allow, on a device that copies from
    /// clients' textures or not ([`Gpu::copies`]).
    fn uses(self, copies: bool) -> (vk::ImageUsageFlags, vk::FormatFeatureFlags) {
        match self {
            ImportedTo::Read => texture_uses(copies),
            ImportedTo::CopyInto => (
                vk::ImageUsageFlags::TRANSFER_DST,
                vk::FormatFeatureFlags::TRANSFER_DST,
            ),
        }
    }
}

/// A format and a modifier a device imports.
#[derive(Debug, Clone, Copy)]
struct Importable {
    format: DrmFormat,
    planes: u32,
    /// The widest and the tallest image it may have.
    longest: (u32, u32),
}

/// How a device makes an image of a format's pixels.
#[derive(Clone, Copy)]
enum Kind {
    Colours { format: vk::Format, has_alpha: bool },
    Video(&'static VideoFormat),
}

impl Kind {
    /// Of the format that DRM names `code`; none for one that is not drawn.
    fn of(code: DrmFourcc) -> Option<Kind> {
        let colours = |(format, has_alpha)| Kind::Colours { format, has_alpha };
        texture_format(code)
            .map(colours)
            .or_else(|| video_format(code).map(Kind::Video))
    }

    fn pixels(self) -> Pixels {
        match self {
            Kind::Colours { format, has_alpha } => Pixels::Of { format, has_alpha },
            Kind::Video(video) => Pixels::Planes {
                format: video.image,
                planes: video.planes,
            },
        }
    }

    /// The size of the image of a picture of `size` pixels.
    fn whole(self, size: (u32, u32)) -> (u32, u32) {
        match self {
            Kind::Colours { .. } => size,
            Kind::Video(_) => VideoFormat::whole(size),
        }
    }

    /// The bytes of a row of each plane of a linear picture of `size` pixels, and its rows.
    fn rows(self, size: (u32, u32)) -> Vec<(u64, u32)> {
        match self {
            Kind::Colours { format, .. } => {
                let pixel = match format {
                    vk::Format::R16G16B16A16_SFLOAT => 8,
                    _ => PIXEL as u64,
                };
                vec![(u64::from(size.0) * pixel, size.1)]
            }
            Kind::Video(video) => video.rows(size).to_vec(),
        }
    }
}

impl Importer {
    /// Whether a device that has `extensions` can import dmabufs.
    pub(crate) fn is_possible(extensions: &[vk::ExtensionProperties]) -> bool {
        EXTENSIONS
            .iter()
            .all(|name| has_extension(extensions, name))
    }

    /// What `device`, `physical` opened with [`EXTENSIONS`], imports to draw, and to copy from if it
    /// `copies` ([`Gpu::copies`]); and what it imports to copy into.
    pub(crate) fn new(
        vulkan: &Instance,
        physical: vk::PhysicalDevice,
        device: &ash::Device,
        copies: bool,
    ) -> Importer {
        let known = |to: ImportedTo, codes| importable(vulkan, physical, codes, to.uses(copies));
        Importer {
            calls: khr::external_memory_fd::Device::new(&vulkan.instance, device),
            read: known(ImportedTo::Read, &FORMATS),
            copied_into: known(ImportedTo::CopyInto, &COPIED_INTO),
        }
    }

    pub(crate) fn formats(&self, to: ImportedTo) -> impl Iterator<Item = DrmFormat> + '_ {
        self.known(to).iter().map(|importable| importable.format)
    }

    fn known(&self, to: ImportedTo) -> &[Importable] {
        match to {
            ImportedTo::Read => &self.read,
            ImportedTo::CopyInto => &self.copied_into,
        }
    }

    /// Makes an image of `buffer`'s own memory on `gpu`, for what `to` says.
    pub(crate) fn import(
        &self,
        gpu: &Arc<Gpu>,
        buffer: &Dmabuf<'_>,
        to: ImportedTo,
    ) -> Result<Image, RenderError> {
        let refused = |why| Err(RenderError::Refused(why));
        if buffer.device != gpu.id {
            return refused("it is for another device");
        }
        let known = |known: &&Importable| known.format == buffer.format;
        let Some(importable) = self.known(to).iter().find(known) else {
            return refused("the device does not import its format and modifier");
        };
        let Some(kind) = Kind::of(buffer.format.code) else {
            return refused("its format is not drawn");
        };
        if buffer.planes.len() != importable.planes as usize || buffer.planes.len() > MOST_PLANES {
            return refused("its modifier has another number of planes");
        }
        if buffer.size.0 == 0 || buffer.size.1 == 0 {
            return refused("it has no pixel");
        }
        let whole = kind.whole(buffer.size);
        if whole.0 > importable.longest.0 || whole.1 > importable.longest.1 {
            return refused("it is larger than the device imports");
        }
        let (file, bytes) = the_one_file(&buffer.planes)?;
        if buffer.format.modifier == DrmModifier::Linear && !rows_lie_within(kind, buffer, bytes) {
            return refused("its rows overlap, or end past its file's end");
        }

        let layouts: Vec<_> = buffer
            .planes
            .iter()
            .map(|plane| {
                vk::SubresourceLayout::default()
                    .offset(u64::from(plane.offset))
                    .row_pitch(u64::from(plane.stride))
            })
            .collect();
        let mut modifier = vk::ImageDrmFormatModifierExplicitCreateInfoEXT::default()
            .drm_format_modifier(buffer.format.modifier.into())
            .plane_layouts(&layouts);
        let mut external = vk::ExternalMemoryImageCreateInfo::default().handle_types(DMA_BUF);
        let (usage, _) = to.uses(gpu.copies);
        let pixels = kind.pixels();
        let views = views_of(pixels);
        let mut views = vk::ImageFormatListCreateInfo::default().view_formats(&views);
        let mut info = Image::info(whole, format_of(pixels), usage)
            .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
            .flags(flags(pixels))
            .push_next(&mut modifier)
            .push_next(&mut external);
        if matches!(pixels, Pixels::Planes { .. }) {
            info = info.push_next(&mut views);
        }
        Image::make(gpu, buffer.size, pixels, &info, |image, needs| {
            // The image the driver laid out as the client says must lie whole in the client's file;
            // lavapipe leaves out where a plane starts, which the check of rows above does not.
            if needs.size > bytes {
                return Err(RenderError::Refused("its file is too short for it"));
            }
            let mut of_file = vk::MemoryFdPropertiesKHR::default();
            // SAFETY: the device is alive and has the extension; the descriptor is open for the
            // call, and the structure is filled by it.
            unsafe {
                self.calls
                    .get_memory_fd_properties(DMA_BUF, file.as_raw_fd(), &mut of_file)
            }
            .map_err(gpu.at("read a dmabuf's kinds of memory"))?;
            let needs = needs.memory_type_bits(needs.memory_type_bits & of_file.memory_type_bits);
            let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
            let own = file
                .try_clone_to_owned()
                .map_err(|_| RenderError::Refused("its file cannot be opened again"))?;
            let mut import = vk::ImportMemoryFdInfoKHR::default()
                .handle_type(DMA_BUF)
                .fd(own.as_raw_fd());
            let info = vk::MemoryAllocateInfo::default()
                .push_next(&mut dedicated)
                .push_next(&mut import);
            let memory = gpu.allocate(
                needs,
                &[vk::MemoryPropertyFlags::empty()],
                Use::Imported,
                info,
            )?;
            // Vulkan owns the descriptor once it has imported it, and closes it.
            let _ = OwnedFd::into_raw_fd(own);
            Ok(memory)
        })
    }
}

/// The format of the whole image that is read as `pixels` says.
fn format_of(pixels: Pixels) -> vk::Format {
    match pixels {
        Pixels::Of { format, .. } | Pixels::Planes { format, .. } => format,
    }
}

/// The formats that image is read in.
fn views_of(pixels: Pixels) -> Vec<vk::Format> {
    match pixels {
        Pixels::Of { format, .. } => vec![format],
        Pixels::Planes { format, planes } => vec![format, planes[0], planes[1]],
    }
}

/// What it is made with.
fn flags(pixels: Pixels) -> vk::ImageCreateFlags {
    match pixels {
        Pixels::Of { .. } => vk::ImageCreateFlags::empty(),
        // Each plane is read in a format of its own.
        Pixels::Planes { .. } => vk::ImageCreateFlags::MUTABLE_FORMAT,
    }
}

/// The formats of `codes`, each with its modifiers, that `physical` imports for `usage`, where a
/// format allows what is `wanted`.
fn importable(
    vulkan: &Instance,
    physical: vk::PhysicalDevice,
    codes: &[DrmFourcc],
    (usage, wanted): (vk::ImageUsageFlags, vk::FormatFeatureFlags),
) -> Vec<Importable> {
    let mut formats = Vec::new();
    for &code in codes {
        let Some(pixels) = Kind::of(code).map(Kind::pixels) else {
            continue;
        };
        // Each plane read apart must allow it too.
        let planes: Vec<_> = match pixels {
            Pixels::Of { .. } => Vec::new(),
            Pixels::Planes { planes, .. } => planes
                .map(|plane| modifiers(vulkan, physical, plane))
                .to_vec(),
        };
        for modifier in modifiers(vulkan, physical, format_of(pixels)) {
            let modifier_code = modifier.drm_format_modifier;
            let allowed = modifier.drm_format_modifier_tiling_features;
            let plane_allows = |of_plane: &Vec<vk::DrmFormatModifierPropertiesEXT>| {
                of_plane.iter().any(|of_plane| {
                    of_plane.drm_format_modifier == modifier_code
                        && of_plane
                            .drm_format_modifier_tiling_features
                            .contains(wanted)
                })
            };
            if !allowed.contains(wanted) || !planes.iter().all(plane_allows) {
                continue;
            }
            if let Some(longest) = longest_sides(vulkan, physical, (pixels, usage), modifier_code) {
                formats.push(Importable {
                    format: DrmFormat {
                        code,
                        modifier: DrmModifier::from(modifier_code),
                    },
                    planes: modifier.drm_format_modifier_plane_count,
                    longest,
                });
            }
        }
    }
    formats
}

/// The modifiers `physical` knows for `format`.
fn modifiers(
    vulkan: &Instance,
    physical: vk::PhysicalDevice,
    format: vk::Format,
) -> Vec<vk::DrmFormatModifierPropertiesEXT> {
    let read = |list: &mut vk::DrmFormatModifierPropertiesListEXT<'_>| {
        let mut properties = vk::FormatProperties2::default().push_next(list);
        // SAFETY: `physical` comes from the instance, alive, and has the extension that defines the
        // structure chained; it is given no place to write to, or as many places as it says.
        unsafe {
            vulkan.instance.get_physical_device_format_properties2(
                physical,
                format,
                &mut properties,
            );
        }
    };
    let mut list = vk::DrmFormatModifierPropertiesListEXT::default();
    read(&mut list);
    let mut found = vec![
        vk::DrmFormatModifierPropertiesEXT::default();
        list.drm_format_modifier_count as usize
    ];
    let mut list = vk::DrmFormatModifierPropertiesListEXT::default()
        .drm_format_modifier_properties(&mut found);
    read(&mut list);
    let count = list.drm_format_modifier_count as usize;
    found.truncate(count);
    found
}

/// The widest and tallest image read as `pixels` says, of `modifier`, that `physical` imports for
/// `usage`; none if it imports none.
fn longest_sides(
    vulkan: &Instance,
    physical: vk::PhysicalDevice,
    (pixels, usage): (Pixels, vk::ImageUsageFlags),
    modifier: u64,
) -> Option<(u32, u32)> {
    let mut of_modifier = vk::PhysicalDeviceImageDrmFormatModifierInfoEXT::default()
        .drm_format_modifier(modifier)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    let mut external = vk::PhysicalDeviceExternalImageFormatInfo::default().handle_type(DMA_BUF);
    let views = views_of(pixels);
    let mut views = vk::ImageFormatListCreateInfo::default().view_formats(&views);
    let mut info = vk::PhysicalDeviceImageFormatInfo2::default()
        .format(format_of(pixels))
        .ty(vk::ImageType::TYPE_2D)
        .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
        .flags(flags(pixels))
        .usage(usage)
        .push_next(&mut of_modifier)
        .push_next(&mut external);
    if matches!(pixels, Pixels::Planes { .. }) {
        info = info.push_next(&mut views);
    }
    let mut shared = vk::ExternalImageFormatProperties::default();
    let mut properties = vk::ImageFormatProperties2::default().push_next(&mut shared);
    // SAFETY: as in `modifiers`; `info` and what it points at live for the call.
    let answer = unsafe {
        vulkan
            .instance
            .get_physical_device_image_format_properties2(physical, &info, &mut properties)
    };
    let longest = properties.image_format_properties.max_extent;
    let importable = shared
        .external_memory_properties
        .external_memory_features
        .contains(vk::ExternalMemoryFeatureFlags::IMPORTABLE);
    (answer.is_ok() && importable).then_some((longest.width, longest.height))
}

/// Whether the rows of each plane of `buffer`, linear, lie apart, and all within its file of `bytes`.
fn rows_lie_within(kind: Kind, buffer: &Dmabuf<'_>, bytes: u64) -> bool {
    let rows = kind.rows(buffer.size);
    rows.len() == buffer.planes.len()
        && rows
            .into_iter()
            .zip(&buffer.planes)
            .all(|((row, rows), plane)| {
                let Some(last) = rows.checked_sub(1) else {
                    return false;
                };
                let stride = u64::from(plane.stride);
                // 32-bit numbers: the product and its two terms hold in 64 bits but for the very
                // largest.
                let end = (stride * u64::from(last)).checked_add(u64::from(plane.offset) + row);
                stride >= row && end.is_some_and(|end| end <= bytes)
            })
}

/// The one file every one of `planes` lies in, and its bytes: Mesa's drivers share a buffer's planes
/// so, a video's too. Vulkan binds a memory for each plane of a video where its format and modifier
/// allow it (`DISJOINT`): on RADV none does, and lavapipe, which says that it does, crashes.
fn the_one_file<'a>(planes: &[DmabufPlane<'a>]) -> Result<(BorrowedFd<'a>, u64), RenderError> {
    let unread = |_| RenderError::Refused("its file cannot be read");
    let first = planes
        .first()
        .ok_or(RenderError::Refused("it has no plane"))?
        .file;
    let mut file = File::from(first.try_clone_to_owned().map_err(unread)?);
    let metadata = file.metadata().map_err(unread)?;
    for plane in &planes[1..] {
        let other = File::from(plane.file.try_clone_to_owned().map_err(unread)?);
        let other = other.metadata().map_err(unread)?;
        if (other.dev(), other.ino()) != (metadata.dev(), metadata.ino()) {
            return Err(RenderError::Refused("its planes lie in several files"));
        }
    }
    // A dma-buf tells its size by its end alone.
    let bytes = file.seek(SeekFrom::End(0)).map_err(unread)?;
    file.rewind().map_err(unread)?;
    if planes.iter().any(|plane| u64::from(plane.offset) >= bytes) {
        return Err(RenderError::Refused("a plane starts past its file's end"));
    }
    Ok((first, bytes))
}

#[cfg(test)]
mod tests {
    use std::os::fd::AsFd;

    use super::*;

    #[test]
    fn planes_in_several_files_are_refused() {
        let folder = std::env::temp_dir();
        let [one, other] = ["one", "other"].map(|name| {
            let path = folder.join(format!("yuna-planes-{}-{name}", std::process::id()));
            std::fs::write(&path, [0; 16]).expect("a file");
            let file = File::open(&path).expect("it opens");
            std::fs::remove_file(&path).expect("it goes");
            file
        });
        let again = one.try_clone().expect("the same file");
        fn plane(file: &File) -> DmabufPlane<'_> {
            DmabufPlane {
                file: file.as_fd(),
                offset: 0,
                stride: 4,
            }
        }
        assert_eq!(
            the_one_file(&[plane(&one), plane(&again)]).map(|(_, bytes)| bytes),
            Ok(16)
        );
        assert!(the_one_file(&[plane(&one), plane(&other)]).is_err());
    }

    #[test]
    fn rows_lie_apart_and_within_the_file_or_are_refused() {
        let file = File::open("/dev/null").expect("a file");
        let fits = |size, offset, stride, bytes, code| {
            let buffer = Dmabuf {
                device: DeviceId::Processor,
                size,
                format: DrmFormat {
                    code,
                    modifier: DrmModifier::Linear,
                },
                planes: vec![DmabufPlane {
                    file: file.as_fd(),
                    offset,
                    stride,
                }],
            };
            let kind = Kind::of(code).expect("a format drawn");
            rows_lie_within(kind, &buffer, bytes)
        };
        let argb = DrmFourcc::Argb8888;
        assert!(fits((10, 4), 0, 40, 160, argb));
        assert!(!fits((10, 4), 0, 40, 159, argb));
        assert!(!fits((10, 4), 0, 39, 1_000, argb), "rows that overlap");
        // The last row needs nothing after it.
        assert!(fits((10, 4), 8, 64, 8 + 3 * 64 + 40, argb));
        assert!(!fits((10, 4), 9, 64, 8 + 3 * 64 + 40, argb));
        assert!(!fits((10, 4), 0, 40, 160, DrmFourcc::Abgr16161616f));
        assert!(fits((10, 4), 0, 80, 320, DrmFourcc::Abgr16161616f));
        let most = u32::MAX;
        assert!(!fits((most, most), most, most, u64::MAX, argb));
        assert!(fits((1, most), most, most, u64::MAX, argb));
    }
}
