//! The renderer's closed set of pipelines (ADR-0082, item 19): every one is compiled from the
//! shaders before a frame needs it, none inside a frame. Those of videos are a part of their own,
//! compiled once a first video is there: most Yunas never show one, and they take megabytes.

#![expect(unsafe_code, reason = "every call of Vulkan's is unsafe")]

use std::fmt;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use ash::vk;
use yuna_colour::steps::BlendFormat;

use crate::error::RenderError;
use crate::gpu::Gpu;
use crate::plan::{CONSTANTS, Contents, Join, RectInstance};

const RECTS_VERT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/rects.vert.spv"));
const FILL_FRAG: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fill.frag.spv"));
const BUFFER_FRAG: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/buffer.frag.spv"));
const VIDEO_FRAG: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/video.frag.spv"));
const FINAL_FRAG: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/final.frag.spv"));

/// Vulkan's name of a format Yuna draws into; none for the float format, Stage 5's. In 8 bits, in the
/// order of `wl_shm`'s two formats that every client may use, blue first, so that a buffer may be
/// copied into it as it is, and it into a client's.
pub(crate) fn target_format(format: BlendFormat) -> Option<vk::Format> {
    match format {
        BlendFormat::Unorm8 => Some(vk::Format::B8G8R8A8_UNORM),
        BlendFormat::Unorm10 => Some(vk::Format::A2B10G10R10_UNORM_PACK32),
        BlendFormat::Float16 => None,
    }
}

/// Vulkan's name of the format of the pictures joined into a target of `format`: 10 bits a colour
/// leave 2 to alpha, too few for what a picture lets through, so its pictures are in 16-bit floats.
pub(crate) fn picture_format(format: BlendFormat) -> Option<vk::Format> {
    match format {
        BlendFormat::Unorm8 => Some(vk::Format::B8G8R8A8_UNORM),
        BlendFormat::Unorm10 => Some(vk::Format::R16G16B16A16_SFLOAT),
        BlendFormat::Float16 => None,
    }
}

/// How many times videos' pipelines are tried: what fails for want of memory may pass later, and a
/// driver that refuses them for good is not asked at every frame.
const MOST_TRIES: u32 = 3;

/// The pipelines, and what they share: compiled once, by whoever asks first.
pub(crate) struct Pipelines {
    gpu: Arc<Gpu>,
    formats: Vec<BlendFormat>,
    sampler: vk::Sampler,
    /// Two combined images and samplers, read by the fragment shader: all but a video take the first
    /// alone.
    pub(crate) set_layout: vk::DescriptorSetLayout,
    pub(crate) layout: vk::PipelineLayout,
    /// All but videos'.
    compiled: OnceLock<Result<Vec<Set>, RenderError>>,
    videos: OnceLock<Vec<VideoSet>>,
    /// How many times they failed; held by whoever compiles them.
    videos_failed: Mutex<u32>,
}

/// One target format's pipelines, but for videos'.
pub(crate) struct Set {
    pub(crate) format: vk::Format,
    /// By [`Contents::IMAGES`], then [`Join`].
    entries: Entries<{ Contents::IMAGES.len() }>,
    /// The last pass; null for a format of pictures alone, which none writes.
    pub(crate) last: vk::Pipeline,
}

/// One target format's pipelines of videos.
struct VideoSet {
    format: vk::Format,
    /// By [`Contents::VIDEOS`], then [`Join`].
    entries: Entries<{ Contents::VIDEOS.len() }>,
}

type Entries<const CONTENTS: usize> = [[vk::Pipeline; Join::ALL.len()]; CONTENTS];

impl Set {
    /// None for a video's contents.
    pub(crate) fn entry(&self, contents: Contents, join: Join) -> Option<vk::Pipeline> {
        let entries = self.entries.get(contents as usize)?;
        Some(entries[join as usize])
    }
}

/// Which of the pipelines a [`PipelineCompiler`] compiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    /// All but videos'.
    Images,
    Videos,
}

/// Compiles some of the renderer's pipelines, on any thread: the caller runs it on one of its own before
/// the first frame that needs them, which otherwise compiles them itself
/// ([`Renderer::draw`](crate::Renderer::draw)).
pub struct PipelineCompiler {
    pub(crate) pipelines: Arc<Pipelines>,
    pub(crate) part: Part,
}

impl fmt::Debug for PipelineCompiler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PipelineCompiler")
            .field("part", &self.part)
            .finish_non_exhaustive()
    }
}

impl PipelineCompiler {
    /// Compiles its pipelines, or waits for whoever is compiling them.
    pub fn run(self) -> Result<(), RenderError> {
        match self.part {
            Part::Images => self.pipelines.compiled().map(|_| ()),
            Part::Videos => self.pipelines.videos().map(|_| ()),
        }
    }
}

impl Pipelines {
    /// What the pipelines share, for targets of `formats`; nothing is compiled yet.
    pub(crate) fn new(gpu: &Arc<Gpu>, formats: &[BlendFormat]) -> Result<Pipelines, RenderError> {
        let mut pipelines = Pipelines {
            gpu: Arc::clone(gpu),
            formats: formats.to_vec(),
            sampler: vk::Sampler::null(),
            set_layout: vk::DescriptorSetLayout::null(),
            layout: vk::PipelineLayout::null(),
            compiled: OnceLock::new(),
            videos: OnceLock::new(),
            videos_failed: Mutex::new(0),
        };
        let device = &gpu.device;
        let info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE);
        // SAFETY: the device is alive and `info` lives for the call. What is made goes into
        // `pipelines` at once, which destroys it.
        pipelines.sampler = unsafe { device.create_sampler(&info, None) }
            .map_err(RenderError::at("make the sampler"))?;
        let samplers = [pipelines.sampler];
        let bindings = [0, 1].map(|binding| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(binding)
                .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::FRAGMENT)
                .immutable_samplers(&samplers)
        });
        let info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
        // SAFETY: as above; the sampler lives as long as the layout.
        pipelines.set_layout = unsafe { device.create_descriptor_set_layout(&info, None) }
            .map_err(RenderError::at("lay out the textures"))?;
        let set_layouts = [pipelines.set_layout];
        let ranges = [vk::PushConstantRange::default()
            .stage_flags(STAGES)
            .size(CONSTANTS as u32)];
        let info = vk::PipelineLayoutCreateInfo::default()
            .set_layouts(&set_layouts)
            .push_constant_ranges(&ranges);
        // SAFETY: as above; the constants are within the 128 bytes every device has.
        pipelines.layout = unsafe { device.create_pipeline_layout(&info, None) }
            .map_err(RenderError::at("lay out the pipelines"))?;
        Ok(pipelines)
    }

    /// Whether every pipeline of `part` is compiled; or, but for videos', failed to.
    pub(crate) fn ready(&self, part: Part) -> bool {
        match part {
            Part::Images => self.compiled.get().is_some(),
            Part::Videos => self.videos.get().is_some(),
        }
    }

    fn compiled(&self) -> Result<&[Set], RenderError> {
        match self.compiled.get_or_init(|| self.compile()) {
            Ok(sets) => Ok(sets),
            Err(error) => Err(error.clone()),
        }
    }

    /// The pipelines of targets of `format`, but for videos'; compiled now if none did before.
    pub(crate) fn set(&self, format: Option<vk::Format>) -> Result<&Set, RenderError> {
        self.compiled()?
            .iter()
            .find(|set| Some(set.format) == format)
            .ok_or(RenderError::Unsupported("a format it was not opened for"))
    }

    fn videos(&self) -> Result<&[VideoSet], RenderError> {
        if let Some(sets) = self.videos.get() {
            return Ok(sets);
        }
        // A count, right even after a panic.
        let mut failed = self
            .videos_failed
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // Whoever held it may have compiled them.
        if let Some(sets) = self.videos.get() {
            return Ok(sets);
        }
        if *failed == MOST_TRIES {
            return Err(RenderError::Unsupported("videos"));
        }
        let sets = self.compile_videos().inspect_err(|_| *failed += 1)?;
        Ok(self.videos.get_or_init(|| sets))
    }

    /// The pipeline that draws a video's `contents` into targets of `format`; compiled now if none did
    /// before. None if it cannot be: the video is missing from this frame, and the next one tries again,
    /// [`MOST_TRIES`] times in all.
    pub(crate) fn video(
        &self,
        format: vk::Format,
        contents: Contents,
        join: Join,
    ) -> Option<vk::Pipeline> {
        let sets = self.videos().ok()?;
        let set = sets.iter().find(|set| set.format == format)?;
        let at = (contents as usize).checked_sub(Contents::IMAGES.len())?;
        Some(set.entries.get(at)?[join as usize])
    }

    /// The formats drawn into, and their pictures', each once.
    fn target_formats(&self) -> Result<Vec<vk::Format>, RenderError> {
        let mut formats: Vec<vk::Format> = Vec::new();
        for &format in &self.formats {
            for format in [target_format(format), picture_format(format)] {
                let format = format.ok_or(RenderError::Unsupported("16-bit floats"))?;
                if !formats.contains(&format) {
                    formats.push(format);
                }
            }
        }
        Ok(formats)
    }

    fn compile(&self) -> Result<Vec<Set>, RenderError> {
        let vertex = self.shader(RECTS_VERT)?;
        let fill = self.shader(FILL_FRAG)?;
        let buffer = self.shader(BUFFER_FRAG)?;
        let last = self.shader(FINAL_FRAG)?;
        let drawn_into: Vec<_> = self.formats.iter().map(|&it| target_format(it)).collect();
        let mut sets = Vec::new();
        for format in self.target_formats()? {
            let entries = Contents::IMAGES.map(|contents| match contents {
                Contents::Fill => (contents, fill.handle),
                _ => (contents, buffer.handle),
            });
            let last = drawn_into.contains(&Some(format)).then_some(last.handle);
            match self.compile_for(format, vertex.handle, entries, last) {
                Ok((entries, last)) => sets.push(Set {
                    format,
                    entries,
                    last,
                }),
                Err(error) => {
                    for set in &sets {
                        self.destroy(&set.entries, set.last);
                    }
                    return Err(error);
                }
            }
        }
        Ok(sets)
    }

    fn compile_videos(&self) -> Result<Vec<VideoSet>, RenderError> {
        self.gpu.faults.video_pipelines()?;
        let vertex = self.shader(RECTS_VERT)?;
        let video = self.shader(VIDEO_FRAG)?;
        let mut sets: Vec<VideoSet> = Vec::new();
        for format in self.target_formats()? {
            let entries = Contents::VIDEOS.map(|contents| (contents, video.handle));
            match self.compile_for(format, vertex.handle, entries, None) {
                Ok((entries, _)) => sets.push(VideoSet { format, entries }),
                Err(error) => {
                    for set in &sets {
                        self.destroy(&set.entries, vk::Pipeline::null());
                    }
                    return Err(error);
                }
            }
        }
        Ok(sets)
    }

    /// The pipelines of targets of `format`: of `entries`, each with the shader beside it, by how they
    /// join what is behind, and the last pass by the shader `last`, null without one.
    fn compile_for<const CONTENTS: usize>(
        &self,
        format: vk::Format,
        vertex: vk::ShaderModule,
        entries: [(Contents, vk::ShaderModule); CONTENTS],
        last: Option<vk::ShaderModule>,
    ) -> Result<(Entries<CONTENTS>, vk::Pipeline), RenderError> {
        let target = [format];
        // Each entry pipeline is one pair of the shader's two constants; the last pass has none.
        let variants: Vec<(Contents, vk::ShaderModule, Join)> = entries
            .iter()
            .flat_map(|&(contents, shader)| Join::ALL.map(|join| (contents, shader, join)))
            .collect();
        let data: Vec<[u8; 8]> = variants
            .iter()
            .map(|&(contents, _, join)| {
                let mut bytes = [0; 8];
                bytes[..4].copy_from_slice(&(contents as u32).to_ne_bytes());
                bytes[4..].copy_from_slice(&(join as u32).to_ne_bytes());
                bytes
            })
            .collect();
        let map = [
            vk::SpecializationMapEntry::default()
                .constant_id(0)
                .offset(0)
                .size(4),
            vk::SpecializationMapEntry::default()
                .constant_id(1)
                .offset(4)
                .size(4),
        ];
        let specialisations: Vec<_> = data
            .iter()
            .map(|bytes| {
                vk::SpecializationInfo::default()
                    .map_entries(&map)
                    .data(bytes)
            })
            .collect();
        let stage = |stage, module| {
            vk::PipelineShaderStageCreateInfo::default()
                .stage(stage)
                .module(module)
                .name(c"main")
        };
        let mut stages: Vec<[vk::PipelineShaderStageCreateInfo<'_>; 2]> = specialisations
            .iter()
            .zip(&variants)
            .map(|(specialisation, &(_, shader, _))| {
                [
                    stage(vk::ShaderStageFlags::VERTEX, vertex),
                    stage(vk::ShaderStageFlags::FRAGMENT, shader)
                        .specialization_info(specialisation),
                ]
            })
            .collect();
        if let Some(last) = last {
            stages.push([
                stage(vk::ShaderStageFlags::VERTEX, vertex),
                stage(vk::ShaderStageFlags::FRAGMENT, last),
            ]);
        }

        let bindings = [vk::VertexInputBindingDescription::default()
            .stride(size_of::<RectInstance>() as u32)
            .input_rate(vk::VertexInputRate::INSTANCE)];
        let attributes = [
            vk::VertexInputAttributeDescription::default().format(vk::Format::R16G16B16A16_UINT)
        ];
        let vertices = vk::PipelineVertexInputStateCreateInfo::default()
            .vertex_binding_descriptions(&bindings)
            .vertex_attribute_descriptions(&attributes);
        let assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
            .topology(vk::PrimitiveTopology::TRIANGLE_STRIP);
        let viewport = vk::PipelineViewportStateCreateInfo::default()
            .viewport_count(1)
            .scissor_count(1);
        let raster = vk::PipelineRasterizationStateCreateInfo::default()
            .polygon_mode(vk::PolygonMode::FILL)
            .cull_mode(vk::CullModeFlags::NONE)
            .line_width(1.0);
        let samples = vk::PipelineMultisampleStateCreateInfo::default()
            .rasterization_samples(vk::SampleCountFlags::TYPE_1);
        // Premultiplied colours over what is there; alpha the same way.
        let blend = |on: bool| {
            [vk::PipelineColorBlendAttachmentState::default()
                .blend_enable(on)
                .src_color_blend_factor(vk::BlendFactor::ONE)
                .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
                .color_blend_op(vk::BlendOp::ADD)
                .src_alpha_blend_factor(vk::BlendFactor::ONE)
                .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
                .alpha_blend_op(vk::BlendOp::ADD)
                .color_write_mask(vk::ColorComponentFlags::RGBA)]
        };
        let (replaced, blended) = (blend(false), blend(true));
        let replace = vk::PipelineColorBlendStateCreateInfo::default().attachments(&replaced);
        let over = vk::PipelineColorBlendStateCreateInfo::default().attachments(&blended);
        let states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
        let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&states);
        let mut targets: Vec<_> = stages
            .iter()
            .map(|_| vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&target))
            .collect();
        let infos: Vec<_> = stages
            .iter()
            .zip(&mut targets)
            .enumerate()
            .map(|(index, (stages, target))| {
                let blends = variants
                    .get(index)
                    .is_some_and(|(_, _, join)| *join != Join::Replace);
                vk::GraphicsPipelineCreateInfo::default()
                    .stages(stages)
                    .vertex_input_state(&vertices)
                    .input_assembly_state(&assembly)
                    .viewport_state(&viewport)
                    .rasterization_state(&raster)
                    .multisample_state(&samples)
                    .color_blend_state(if blends { &over } else { &replace })
                    .dynamic_state(&dynamic)
                    .layout(self.layout)
                    .push_next(target)
            })
            .collect();
        let device = &self.gpu.device;
        // SAFETY: the device, the shaders and the layout are alive; the infos and all they point at
        // live for the call; the shaders match the layout, the vertices and the target they are
        // given, which the validation layer checks in the tests.
        let made =
            unsafe { device.create_graphics_pipelines(vk::PipelineCache::null(), &infos, None) };
        let made = made.map_err(|(made, result)| {
            for pipeline in made {
                // SAFETY: just made, or null, which Vulkan ignores; nothing uses it.
                unsafe { device.destroy_pipeline(pipeline, None) };
            }
            self.gpu.at("compile the pipelines")(result)
        })?;
        let mut made = made.into_iter();
        let mut next = || made.next().unwrap_or_default();
        let entries = std::array::from_fn(|_| std::array::from_fn(|_| next()));
        Ok((entries, next()))
    }

    fn shader(&self, spirv: &[u8]) -> Result<Shader<'_>, RenderError> {
        let words: Vec<u32> = spirv
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&word| u32::from_ne_bytes(word))
            .collect();
        let info = vk::ShaderModuleCreateInfo::default().code(&words);
        // SAFETY: the device is alive; the code is SPIR-V, as glslang wrote it for Vulkan 1.3, and
        // lives for the call.
        let handle = unsafe { self.gpu.device.create_shader_module(&info, None) }
            .map_err(self.gpu.at("load a shader"))?;
        Ok(Shader {
            gpu: &self.gpu,
            handle,
        })
    }

    fn destroy<const CONTENTS: usize>(&self, entries: &Entries<CONTENTS>, last: vk::Pipeline) {
        for &pipeline in entries.iter().flatten().chain([&last]) {
            // SAFETY: the pipelines are this device's, and the GPU is done with them: they go with
            // the renderer, after its last frame, or before any was drawn.
            unsafe { self.gpu.device.destroy_pipeline(pipeline, None) };
        }
    }
}

/// The stages that read the constants.
pub(crate) const STAGES: vk::ShaderStageFlags = vk::ShaderStageFlags::from_raw(
    vk::ShaderStageFlags::VERTEX.as_raw() | vk::ShaderStageFlags::FRAGMENT.as_raw(),
);

struct Shader<'a> {
    gpu: &'a Gpu,
    handle: vk::ShaderModule,
}

impl Drop for Shader<'_> {
    fn drop(&mut self) {
        // SAFETY: a module is only read while pipelines are compiled from it, which is over.
        unsafe { self.gpu.device.destroy_shader_module(self.handle, None) };
    }
}

impl Drop for Pipelines {
    fn drop(&mut self) {
        if let Some(Ok(sets)) = self.compiled.get() {
            for set in sets {
                self.destroy(&set.entries, set.last);
            }
        }
        if let Some(sets) = self.videos.get() {
            for set in sets {
                self.destroy(&set.entries, vk::Pipeline::null());
            }
        }
        let device = &self.gpu.device;
        // SAFETY: the renderer that drew with them waited for its last frame before it let them go;
        // a handle never made is null, which Vulkan ignores.
        unsafe {
            device.destroy_pipeline_layout(self.layout, None);
            device.destroy_descriptor_set_layout(self.set_layout, None);
            device.destroy_sampler(self.sampler, None);
        }
    }
}
