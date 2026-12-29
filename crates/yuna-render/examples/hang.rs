//! What a program that hangs the GPU costs the others: one Vulkan device, the *culprit*, is given a
//! shader that never ends, while Yuna's renderer, the *bystander*, draws on with a device of its own.
//! It tells the longest time the bystander went without a frame, whether the kernel's recovery took
//! its device too, and how long it took to draw again, opening the GPU again as Yuna does.
//!
//! ```sh
//! hang /dev/dri/renderD128          # a rehearsal: the shader ends at once, nothing hangs
//! hang /dev/dri/renderD128 --hang   # for real
//! ```
//!
//! **For real, it may end the whole session**: the kernel resets the GPU for everyone if it cannot stop the
//! shader alone. The owner alone runs it so, by the steps of `docs/owner-runs.md`. A rehearsal is
//! harmless; `processor` in place of the node rehearses on lavapipe.

#![expect(
    unsafe_code,
    reason = "the culprit calls Vulkan itself: the renderer has nothing that hangs a GPU"
)]

use std::error::Error;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use ash::vk;
use yuna_colour::steps::{BlendFormat, BlendTarget, FinalSteps};
use yuna_render::{
    BufferInfo, Canvas, ClientBuffers, DeviceInfo, FrameTimes, QueuePriority, RenderError,
    Renderer, Vulkan,
};
use yuna_scene::{
    Batch, Colour, Effects, Filter, Latch, NodeId, Owner, Scene, SceneId, ViewConfig, ViewId,
    ZOrder,
};
use yuna_types::{BufferId, BufferRect, DeviceId, FrameId, Point, Rect, Scale, Transform};

/// The bystander's image, in pixels: the owner's screen's.
const SIZE: (u32, u32) = (3840, 2160);
const FORMAT: BlendFormat = BlendFormat::Unorm8;
/// Between two of its frames: 240 a second.
const PERIOD: Duration = Duration::from_micros(4_167);
/// How long it draws before the culprit starts, and once the culprit has ended.
const APART: Duration = Duration::from_secs(2);
/// How long the culprit is waited for: amdgpu gives a shader ten seconds, then recovers.
const LONGEST: Duration = Duration::from_secs(40);
/// Between two tries at opening the GPU again, as Yuna does.
const AGAIN_AFTER: Duration = Duration::from_secs(1);

/// `void main() { while (flag.waits != 0) {} }`, `flag` a coherent, volatile buffer whose address is the
/// one push constant, compiled by glslang 16.6.0, its names left out.
#[rustfmt::skip]
const SPIN: [u32; 184] = [
    0x7230203, 0x10600, 0x8000b, 0x20, 0x0, 0x20011, 0x1, 0x20011,
    0x14e3, 0x6000b, 0x1, 0x4c534c47, 0x6474732e, 0x3035342e, 0x0, 0x3000e,
    0x14e4, 0x1, 0x6000f, 0x5, 0x4, 0x6e69616d, 0x0, 0x10,
    0x60010, 0x4, 0x11, 0x40, 0x1, 0x1, 0x30047, 0xc,
    0x2, 0x50048, 0xc, 0x0, 0x23, 0x0, 0x30047, 0xe,
    0x2, 0x40048, 0xe, 0x0, 0x15, 0x40048, 0xe, 0x0,
    0x17, 0x50048, 0xe, 0x0, 0x23, 0x0, 0x20013, 0x2,
    0x30021, 0x3, 0x2, 0x30027, 0xb, 0x14e5, 0x3001e, 0xc,
    0xb, 0x40015, 0xd, 0x20, 0x0, 0x3001e, 0xe, 0xd,
    0x40020, 0xb, 0x14e5, 0xe, 0x40020, 0xf, 0x9, 0xc,
    0x4003b, 0xf, 0x10, 0x9, 0x40015, 0x11, 0x20, 0x1,
    0x4002b, 0x11, 0x12, 0x0, 0x40020, 0x13, 0x9, 0xb,
    0x40020, 0x16, 0x14e5, 0xd, 0x4002b, 0xd, 0x19, 0x0,
    0x20014, 0x1a, 0x40017, 0x1c, 0xd, 0x3, 0x4002b, 0xd,
    0x1d, 0x40, 0x4002b, 0xd, 0x1e, 0x1, 0x6002c, 0x1c,
    0x1f, 0x1d, 0x1e, 0x1e, 0x50036, 0x2, 0x4, 0x0,
    0x3, 0x200f8, 0x5, 0x200f9, 0x6, 0x200f8, 0x6, 0x400f6,
    0x8, 0x9, 0x0, 0x200f9, 0xa, 0x200f8, 0xa, 0x50041,
    0x13, 0x14, 0x10, 0x12, 0x4003d, 0xb, 0x15, 0x14,
    0x50041, 0x16, 0x17, 0x15, 0x12, 0x6003d, 0xd, 0x18,
    0x17, 0x2, 0x10, 0x500ab, 0x1a, 0x1b, 0x18, 0x19,
    0x400fa, 0x1b, 0x7, 0x8, 0x200f8, 0x7, 0x200f9, 0x9,
    0x200f8, 0x9, 0x200f9, 0x6, 0x200f8, 0x8, 0x100fd, 0x10038,
];

/// The scene is one plain colour: no client, no buffer.
struct NoBuffers;

impl ClientBuffers for NoBuffers {
    fn info(&mut self, _: BufferId) -> Option<BufferInfo<'_>> {
        None
    }

    fn copy(&mut self, _: BufferId, _: BufferRect, _: &mut [u8]) -> bool {
        false
    }
}

/// The device that hangs. Nothing of it is destroyed: the program ends, and the kernel frees all.
struct Culprit {
    _entry: ash::Entry,
    _instance: ash::Instance,
    device: ash::Device,
    fence: vk::Fence,
}

impl Culprit {
    /// Opens a device of its own on the GPU named `name`, and has it run the shader, which ends at once
    /// unless it `hangs`.
    fn start(name: &str, hangs: bool) -> Result<Culprit, Box<dyn Error>> {
        // SAFETY: every call is given objects made here from one another, alive until the program ends;
        // the memory is mapped, written within its four bytes before the shader is given its address, and
        // each structure outlives the call that reads it.
        unsafe {
            let entry = ash::Entry::load()?;
            let application = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_3);
            let info = vk::InstanceCreateInfo::default().application_info(&application);
            let instance = entry.create_instance(&info, None)?;
            let named = |physical: &vk::PhysicalDevice| {
                let properties = instance.get_physical_device_properties(*physical);
                properties
                    .device_name_as_c_str()
                    .is_ok_and(|n| n.to_bytes() == name.as_bytes())
            };
            let physical = instance.enumerate_physical_devices()?;
            let physical = physical
                .into_iter()
                .find(named)
                .ok_or("the GPU is not there")?;
            let families = instance.get_physical_device_queue_family_properties(physical);
            let computes = |f: &vk::QueueFamilyProperties| {
                f.queue_flags
                    .contains(vk::QueueFlags::GRAPHICS | vk::QueueFlags::COMPUTE)
            };
            let family = families
                .iter()
                .position(computes)
                .ok_or("no queue computes")? as u32;
            let queues = [vk::DeviceQueueCreateInfo::default()
                .queue_family_index(family)
                .queue_priorities(&[1.0])];
            let mut addresses =
                vk::PhysicalDeviceVulkan12Features::default().buffer_device_address(true);
            let info = vk::DeviceCreateInfo::default()
                .queue_create_infos(&queues)
                .push_next(&mut addresses);
            let device = instance.create_device(physical, &info, None)?;

            let info = vk::BufferCreateInfo::default()
                .size(16)
                .usage(vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS);
            let buffer = device.create_buffer(&info, None)?;
            let needs = device.get_buffer_memory_requirements(buffer);
            let types = instance.get_physical_device_memory_properties(physical);
            let written =
                vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
            let fits = |(n, t): &(usize, &vk::MemoryType)| {
                needs.memory_type_bits & (1 << n) != 0 && t.property_flags.contains(written)
            };
            let types = types.memory_types_as_slice();
            let kind = types
                .iter()
                .enumerate()
                .find(fits)
                .ok_or("no memory to write")?;
            let mut flags = vk::MemoryAllocateFlagsInfo::default()
                .flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);
            let info = vk::MemoryAllocateInfo::default()
                .allocation_size(needs.size)
                .memory_type_index(kind.0 as u32)
                .push_next(&mut flags);
            let memory = device.allocate_memory(&info, None)?;
            device.bind_buffer_memory(buffer, memory, 0)?;
            let mapped = device.map_memory(memory, 0, 4, vk::MemoryMapFlags::empty())?;
            mapped.cast::<u32>().write(u32::from(hangs));
            let info = vk::BufferDeviceAddressInfo::default().buffer(buffer);
            let address = device.get_buffer_device_address(&info);

            let constants = [vk::PushConstantRange::default()
                .stage_flags(vk::ShaderStageFlags::COMPUTE)
                .size(8)];
            let info = vk::PipelineLayoutCreateInfo::default().push_constant_ranges(&constants);
            let layout = device.create_pipeline_layout(&info, None)?;
            let info = vk::ShaderModuleCreateInfo::default().code(&SPIN);
            let module = device.create_shader_module(&info, None)?;
            let stage = vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::COMPUTE)
                .module(module)
                .name(c"main");
            let info = vk::ComputePipelineCreateInfo::default()
                .stage(stage)
                .layout(layout);
            let pipelines =
                device.create_compute_pipelines(vk::PipelineCache::null(), &[info], None);
            let pipeline = pipelines.map_err(|(_, error)| error)?[0];

            let info = vk::CommandPoolCreateInfo::default().queue_family_index(family);
            let pool = device.create_command_pool(&info, None)?;
            let info = vk::CommandBufferAllocateInfo::default()
                .command_pool(pool)
                .command_buffer_count(1);
            let commands = device.allocate_command_buffers(&info)?[0];
            device.begin_command_buffer(commands, &vk::CommandBufferBeginInfo::default())?;
            device.cmd_bind_pipeline(commands, vk::PipelineBindPoint::COMPUTE, pipeline);
            let stages = vk::ShaderStageFlags::COMPUTE;
            device.cmd_push_constants(commands, layout, stages, 0, &address.to_ne_bytes());
            // More than any GPU runs at once: none of its units is left to the bystander.
            device.cmd_dispatch(commands, 256, 16, 1);
            device.end_command_buffer(commands)?;
            let fence = device.create_fence(&vk::FenceCreateInfo::default(), None)?;
            let commands = [commands];
            let info = vk::SubmitInfo::default().command_buffers(&commands);
            device.queue_submit(device.get_device_queue(family, 0), &[info], fence)?;
            Ok(Culprit {
                _entry: entry,
                _instance: instance,
                device,
                fence,
            })
        }
    }

    /// How its work ended, once it did.
    fn ended(&self) -> Option<&'static str> {
        // SAFETY: the fence is the device's, both alive.
        match unsafe { self.device.get_fence_status(self.fence) } {
            Ok(true) => Some("its shader ended"),
            Ok(false) => None,
            Err(vk::Result::ERROR_DEVICE_LOST) => Some("it lost its device"),
            Err(_) => Some("it cannot tell"),
        }
    }
}

/// What the bystander draws: a plain colour that changes at each frame.
struct Plain {
    scene: Scene,
    effects: Effects,
    batch: Batch,
    fill: NodeId,
    view: ViewId,
    frame: u64,
}

impl Plain {
    fn new() -> Result<Plain, Box<dyn Error>> {
        let (mut scene, mut effects) = (Scene::new(SceneId(1)), Effects::new());
        let mut batch = Batch::new();
        let whole = Rect::new(0.0, 0.0, f64::from(SIZE.0), f64::from(SIZE.1));
        let root = scene.new_node_id(Owner::Yuna);
        batch.create_group(root, None, ZOrder::Top);
        batch.set_size(root, whole.size());
        let fill = scene.new_node_id(Owner::Yuna);
        batch.create_fill(fill, Some(root), ZOrder::Top);
        batch.set_size(fill, whole.size());
        let refused = |refusal| format!("the scene refuses its batch: {refusal:?}");
        scene.apply(&batch, &mut effects).map_err(refused)?;
        let view = scene.add_view(ViewConfig {
            root,
            origin: Point { x: 0.0, y: 0.0 },
            scale: Scale::ONE,
            transform: Transform::Normal,
            width: SIZE.0,
            height: SIZE.1,
            frames_in_flight: 1,
            steps: FinalSteps::NONE,
            target: BlendTarget::sdr(FORMAT),
            filter: Filter::OUTPUT,
            copies: None,
        });
        let view = view.map_err(|refusal| format!("the scene refuses its view: {refusal:?}"))?;
        Ok(Plain {
            scene,
            effects,
            batch,
            fill,
            view,
            frame: 0,
        })
    }

    /// Draws the next frame, and waits for it.
    fn draw(&mut self, renderer: &mut Renderer, canvas: &mut Canvas) -> Result<(), RenderError> {
        self.frame += 1;
        self.batch.clear();
        let shade = if self.frame.is_multiple_of(2) {
            0.25
        } else {
            0.75
        };
        let colour = Colour {
            red: shade,
            green: 0.5,
            blue: 0.5,
            alpha: 1.0,
        };
        self.batch.set_colour(self.fill, colour);
        self.scene
            .apply(&self.batch, &mut self.effects)
            .expect("a colour");
        let latched = self
            .scene
            .latch(self.view, FrameId(self.frame), &mut self.effects);
        let Ok(Latch::List(list)) = latched else {
            panic!("the view gives a list: its colour changed");
        };
        let drawn = renderer.draw(&list, canvas, &mut NoBuffers);
        let ended = drawn.and_then(|frame| {
            // A frame late for a second or two is only late: the kernel has not given up yet.
            renderer.wait(&frame, LONGEST)
        });
        self.scene.return_list(list, &mut self.effects);
        ended
    }
}

fn open(vulkan: &Vulkan, info: &DeviceInfo) -> Result<(Renderer, Canvas), RenderError> {
    let (priority, times) = (QueuePriority::Normal, FrameTimes::Noted);
    let renderer = Renderer::open(vulkan, info, &[FORMAT], priority, times)?;
    let canvas = renderer.canvas(SIZE, FORMAT, 1)?;
    Ok((renderer, canvas))
}

fn run(node: &str, hangs: bool) -> Result<(), Box<dyn Error>> {
    let vulkan = Vulkan::load(false)?;
    let devices = vulkan.devices()?;
    let named = |info: &&DeviceInfo| match info.id {
        DeviceId::Processor => node == "processor",
        DeviceId::Gpu { minor, .. } => node == format!("/dev/dri/renderD{minor}"),
    };
    let info = devices.iter().find(named);
    let info = info.ok_or_else(|| format!("no Vulkan device draws on {node}"))?;
    println!(
        "{}, {}",
        info.name,
        if hangs {
            "hung for real"
        } else {
            "a rehearsal"
        }
    );
    let (mut renderer, mut canvas) = open(&vulkan, info)?;
    let mut plain = Plain::new()?;
    plain.draw(&mut renderer, &mut canvas)?;

    let began = Instant::now();
    let mut culprit = None;
    let mut started = None;
    let mut ended: Option<Instant> = None;
    let mut last_frame = Instant::now();
    let (mut longest_before, mut longest) = (Duration::ZERO, Duration::ZERO);
    let mut losses = 0;
    loop {
        if culprit.is_none() && began.elapsed() >= APART {
            culprit = Some(Culprit::start(&info.name, hangs)?);
            started = Some(Instant::now());
            // Opening its device, on this thread, held up the bystander, not its shader.
            last_frame = Instant::now();
            println!("the culprit is given its shader");
        }
        if let (Some(culprit), Some(started), None) = (&culprit, started, ended)
            && let Some(how) = culprit.ended()
        {
            println!("the culprit, after {:.1?}: {how}", started.elapsed());
            ended = Some(Instant::now());
        }
        match plain.draw(&mut renderer, &mut canvas) {
            Ok(()) => {
                let gap = last_frame.elapsed();
                let kept = if started.is_none() {
                    &mut longest_before
                } else {
                    &mut longest
                };
                *kept = gap.max(*kept);
                last_frame = Instant::now();
            }
            Err(RenderError::DeviceLost) => {
                losses += 1;
                println!(
                    "the bystander lost its device, {:.1?} after its last frame",
                    last_frame.elapsed()
                );
                (renderer, canvas) = loop {
                    match open(&vulkan, info) {
                        Ok(opened) => break opened,
                        Err(error) if last_frame.elapsed() < LONGEST => {
                            println!("it does not open again yet: {error}");
                            std::thread::sleep(AGAIN_AFTER);
                        }
                        Err(error) => return Err(error.into()),
                    }
                };
            }
            Err(error) => return Err(error.into()),
        }
        if ended.is_some_and(|ended| ended.elapsed() >= APART) {
            break;
        }
        if started.is_some_and(|started| started.elapsed() >= LONGEST) {
            println!("the culprit still runs after {LONGEST:?}");
            break;
        }
        std::thread::sleep(PERIOD);
    }
    println!(
        "longest between two frames of the bystander: {longest_before:.1?} before, {longest:.1?} since"
    );
    println!("devices the bystander lost: {losses}");
    Ok(())
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let (node, hangs) = match arguments.as_slice() {
        [node] => (node, false),
        [node, hang] if hang == "--hang" => (node, true),
        _ => {
            eprintln!("usage: hang /dev/dri/renderD<minor>|processor [--hang]");
            return ExitCode::FAILURE;
        }
    };
    match run(node, hangs) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("hang: {error}");
            ExitCode::FAILURE
        }
    }
}
