//! Buffers in luma and chroma, as video decoders give them: a plane of luma, then one of chroma, a pair
//! of numbers for each two columns and two rows of pixels. Each plane is read as a texture of its own,
//! and `shaders/entry.frag` makes red, green and blue of them. Refused: Vulkan's own conversion
//! (`VkSamplerYcbcrConversion`), which asks for a pipeline for each format, matrix, range and place of
//! the chroma, reads no texel by its place, and rounds as each driver likes.
//!
//! Nothing in a buffer says how its codes were made. Each format is read as most of its videos are: of
//! limited range, luma from 16 to 235 and chroma from 16 to 240 in 8 bits, and each chroma taken on the
//! left column of the two that share it, between their rows.

use ash::vk;
use drm_fourcc::DrmFourcc;
use yuna_types::BufferRect;

/// A format of two planes.
#[derive(Debug)]
pub(crate) struct VideoFormat {
    code: DrmFourcc,
    /// Vulkan's name of both planes together, and of each alone.
    pub(crate) image: vk::Format,
    pub(crate) planes: [vk::Format; 2],
    /// The bytes of one number: a luma, or half a chroma.
    number: u32,
    /// The parts of red and of blue in luma, the rest being green: the matrix its videos are taken to
    /// be made with.
    red_and_blue: [f64; 2],
}

/// The formats read: those of hardware decoders, 8 bits a number and 10.
const FORMATS: [VideoFormat; 2] = [
    VideoFormat {
        code: DrmFourcc::Nv12,
        image: vk::Format::G8_B8R8_2PLANE_420_UNORM,
        planes: [vk::Format::R8_UNORM, vk::Format::R8G8_UNORM],
        number: 1,
        // BT.709's.
        red_and_blue: [0.2126, 0.0722],
    },
    VideoFormat {
        code: DrmFourcc::P010,
        image: vk::Format::G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16,
        planes: [vk::Format::R16_UNORM, vk::Format::R16G16_UNORM],
        number: 2,
        // BT.2020's.
        red_and_blue: [0.2627, 0.0593],
    },
];

/// The format of two planes that DRM names `code`, if it is one that is read.
pub(crate) fn video_format(code: DrmFourcc) -> Option<&'static VideoFormat> {
    FORMATS.iter().find(|format| format.code == code)
}

/// Whether a buffer of `format` holds a video's picture, in luma and chroma, which has pipelines of its own
/// ([`Renderer::video_compiler`](crate::Renderer::video_compiler)).
pub fn is_video(format: DrmFourcc) -> bool {
    video_format(format).is_some()
}

/// What the shader takes of a video, by the names it gives them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Numbers {
    pub(crate) black: f32,
    pub(crate) luma_gain: f32,
    pub(crate) red_part: f32,
    pub(crate) blue_part: f32,
    pub(crate) grey: f32,
    pub(crate) chroma_gain: f32,
}

impl VideoFormat {
    /// The size of its image for a picture of `size` pixels: even, since two columns and two rows
    /// share a chroma. The last ones of an odd picture have theirs, shared with pixels never shown.
    pub(crate) fn whole((width, height): (u32, u32)) -> (u32, u32) {
        let even = |side: u32| side.checked_next_multiple_of(2).unwrap_or(side);
        (even(width), even(height))
    }

    /// The bytes of a row of each plane, and its rows, for a picture of `size` pixels.
    pub(crate) fn rows(&self, size: (u32, u32)) -> [(u64, u32); 2] {
        let (width, height) = VideoFormat::whole(size);
        let row = u64::from(width) * u64::from(self.number);
        [(row, height), (row, height / 2)]
    }

    /// The numbers of its pictures.
    pub(crate) fn numbers(&self) -> Numbers {
        // H.273 gives the codes of 8 bits; those of more bits are the same, times a power of 2, in the
        // highest bits of a number. A texel is its number over the highest of its bytes.
        let highest = f64::from(1u32 << (8 * self.number)) - 1.0;
        let of_8_bits = f64::from(1u32 << (8 * self.number - 8)) / highest;
        let (black, white, grey, chroma) = (16.0, 235.0, 128.0, 224.0);
        let [red_part, blue_part] = self.red_and_blue.map(|part| part as f32);
        Numbers {
            black: (black * of_8_bits) as f32,
            luma_gain: (1.0 / ((white - black) * of_8_bits)) as f32,
            red_part,
            blue_part,
            grey: (grey * of_8_bits) as f32,
            chroma_gain: (1.0 / (chroma * of_8_bits)) as f32,
        }
    }
}

/// The pixels of a buffer of `format` and `size` whose colours change with those of `changed`: more than
/// them in a video, whose chroma is shared by two columns and two rows, and filtered at any size. What a
/// scene is told changed of a buffer is widened so, or old colours stay around the change.
pub fn recoloured(format: DrmFourcc, changed: BufferRect, size: (u32, u32)) -> BufferRect {
    if video_format(format).is_none() {
        return changed;
    }
    // The pairs that it touches, and one more on each side.
    let widened = |start: u32, length: u32, side: u32| {
        let near = (start / 2 * 2).saturating_sub(2);
        let far = start.saturating_add(length).saturating_add(3) / 2 * 2;
        (near, far.min(side).saturating_sub(near))
    };
    let (x, width) = widened(changed.x, changed.width, size.0);
    let (y, height) = widened(changed.y, changed.height, size.1);
    BufferRect {
        x,
        y,
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Red, green and blue of a texel of luma and one of chroma, as the shader computes them.
    fn shown(numbers: &Numbers, luma: f64, chroma: [f64; 2]) -> [f64; 3] {
        let of = |value: f32| f64::from(value);
        let luma = of(numbers.luma_gain) * (luma - of(numbers.black));
        let [cb, cr] = chroma.map(|chroma| of(numbers.chroma_gain) * (chroma - of(numbers.grey)));
        let (red_part, blue_part) = (of(numbers.red_part), of(numbers.blue_part));
        let red = luma + 2.0 * (1.0 - red_part) * cr;
        let blue = luma + 2.0 * (1.0 - blue_part) * cb;
        let green = (luma - red_part * red - blue_part * blue) / (1.0 - red_part - blue_part);
        [red, green, blue]
    }

    fn assert_near(shown: [f64; 3], expected: [f64; 3], within: f64, what: &str) {
        let near = |(a, b): (f64, f64)| (a - b).abs() <= within;
        assert!(
            shown.into_iter().zip(expected).all(near),
            "{what}: {shown:?}, expected {expected:?}"
        );
    }

    /// The colours of the bars that broadcasters send, whose codes the standards print: SMPTE RP 219
    /// for BT.709, ITU-R BT.2111 for BT.2020 in 10 bits.
    #[test]
    fn known_codes_give_the_colours_they_stand_for() {
        let [nv12, p010] = &FORMATS;
        let eight = |[luma, cb, cr]: [u32; 3]| [luma, cb, cr].map(|code| f64::from(code) / 255.0);
        let ten = |codes: [u32; 3]| codes.map(|code| f64::from(code << 6) / 65_535.0);
        let one_code = 2.5 / 219.0;
        for (format, [luma, cb, cr], colour) in [
            (nv12, eight([235, 128, 128]), [1.0; 3]),
            (nv12, eight([16, 128, 128]), [0.0; 3]),
            (nv12, eight([63, 102, 240]), [1.0, 0.0, 0.0]),
            (nv12, eight([173, 42, 26]), [0.0, 1.0, 0.0]),
            (nv12, eight([32, 240, 118]), [0.0, 0.0, 1.0]),
            (p010, ten([940, 512, 512]), [1.0; 3]),
            (p010, ten([294, 387, 960]), [1.0, 0.0, 0.0]),
            (p010, ten([658, 189, 100]), [0.0, 1.0, 0.0]),
            (p010, ten([116, 960, 476]), [0.0, 0.0, 1.0]),
        ] {
            let what = format!("{:?}, {luma}, {cb}, {cr}", format.code);
            let shown = shown(&format.numbers(), luma, [cb, cr]);
            assert_near(shown, colour, one_code, &what);
        }
    }

    #[test]
    fn a_change_recolours_the_pairs_around_it() {
        let size = (41, 30);
        let rect = |x, y, width, height| BufferRect {
            x,
            y,
            width,
            height,
        };
        for (changed, widened) in [
            (rect(10, 10, 2, 2), rect(8, 8, 6, 6)),
            (rect(11, 11, 1, 1), rect(8, 8, 6, 6)),
            (rect(11, 10, 2, 3), rect(8, 8, 8, 8)),
            (rect(0, 0, 1, 1), rect(0, 0, 4, 4)),
            (rect(40, 29, 1, 1), rect(38, 26, 3, 4)),
            (rect(0, 0, 41, 30), rect(0, 0, 41, 30)),
        ] {
            assert_eq!(recoloured(DrmFourcc::Nv12, changed, size), widened);
            assert_eq!(recoloured(DrmFourcc::Xrgb8888, changed, size), changed);
        }
    }

    #[test]
    fn rows_hold_whole_pairs_of_pixels() {
        let [nv12, p010] = &FORMATS;
        assert_eq!(nv12.rows((640, 480)), [(640, 480), (640, 240)]);
        assert_eq!(p010.rows((640, 480)), [(1280, 480), (1280, 240)]);
        assert_eq!(nv12.rows((641, 481)), [(642, 482), (642, 241)]);
        assert_eq!(VideoFormat::whole((u32::MAX, 1)), (u32::MAX, 2));
    }
}
