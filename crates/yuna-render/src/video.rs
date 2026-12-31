//! Buffers in luma and chroma, as video decoders give them: a plane of luma, then one of chroma, a pair
//! of numbers for each two columns and two rows of pixels. Each plane is read as a texture of its own,
//! and `shaders/entry.frag` makes red, green and blue of them. Refused: Vulkan's own conversion
//! (`VkSamplerYcbcrConversion`), which asks for a pipeline for each format, matrix, range and place of
//! the chroma, reads no texel by its place, and rounds as each driver likes.

use ash::vk;
use drm_fourcc::DrmFourcc;
use yuna_colour::video::{ChromaSite, Matrix, Range, VideoCoding};

/// A format of two planes.
#[derive(Debug)]
pub(crate) struct VideoFormat {
    code: DrmFourcc,
    /// Vulkan's name of both planes together, and of each alone.
    pub(crate) image: vk::Format,
    pub(crate) planes: [vk::Format; 2],
    /// The bytes of one number: a luma, or half a chroma.
    number: u32,
    /// The bits of one number that mean something, the highest ones.
    bits: i32,
    /// What its pictures are taken for when their client does not say.
    unsaid: VideoCoding,
}

/// The formats read: those of hardware decoders, 8 bits a number and 10.
const FORMATS: [VideoFormat; 2] = [
    VideoFormat {
        code: DrmFourcc::Nv12,
        image: vk::Format::G8_B8R8_2PLANE_420_UNORM,
        planes: [vk::Format::R8_UNORM, vk::Format::R8G8_UNORM],
        number: 1,
        bits: 8,
        unsaid: VideoCoding {
            matrix: Matrix::Bt709,
            range: Range::Limited,
            site: ChromaSite::Left,
        },
    },
    VideoFormat {
        code: DrmFourcc::P010,
        image: vk::Format::G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16,
        planes: [vk::Format::R16_UNORM, vk::Format::R16G16_UNORM],
        number: 2,
        bits: 10,
        unsaid: VideoCoding {
            matrix: Matrix::Bt2020,
            range: Range::Limited,
            site: ChromaSite::Left,
        },
    },
];

/// The format of two planes that DRM names `code`, if it is one that is read.
pub(crate) fn video_format(code: DrmFourcc) -> Option<&'static VideoFormat> {
    FORMATS.iter().find(|format| format.code == code)
}

/// What the shader takes of a video, by the names it gives them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Numbers {
    pub(crate) black: f32,
    pub(crate) luma_gain: f32,
    pub(crate) red_part: f32,
    pub(crate) blue_part: f32,
    /// Two 16-bit floats, the first in the low bits.
    pub(crate) site: u32,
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

    /// The numbers of a picture coded as `coding` says, or as its format's are by habit.
    pub(crate) fn numbers(&self, coding: Option<VideoCoding>) -> Numbers {
        let VideoCoding {
            matrix,
            range,
            site,
        } = coding.unwrap_or(self.unsaid);
        // H.273 gives the codes of 8 bits; those of more bits are the same, times a power of 2. A
        // texel is its number over the highest of its bytes, whose low bits may mean nothing.
        let code = f64::from(1u32 << (8 * self.number)) - 1.0;
        let texel_of_8_bits = f64::from(1u32 << (8 * self.number - 8)) / code;
        let highest = (f64::from(1u32 << self.bits) - 1.0) / 2f64.powi(self.bits - 8);
        let (black, white, chroma) = match range {
            Range::Limited => (16.0, 235.0, 224.0),
            Range::Full => (0.0, highest, highest),
        };
        let [red_part, blue_part] = matrix.red_and_blue().map(|part| part as f32);
        let [right, down] = site.offset().map(half_float);
        Numbers {
            black: (black * texel_of_8_bits) as f32,
            luma_gain: (1.0 / ((white - black) * texel_of_8_bits)) as f32,
            red_part,
            blue_part,
            site: u32::from(down) << 16 | u32::from(right),
            grey: (128.0 * texel_of_8_bits) as f32,
            chroma_gain: (1.0 / (chroma * texel_of_8_bits)) as f32,
        }
    }
}

/// 0, a half or 1 as a 16-bit float.
fn half_float(offset: f64) -> u16 {
    match offset {
        0.0 => 0,
        0.5 => 0x3800,
        _ => 0x3C00,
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
    /// for BT.709, ITU-R BT.1729 for BT.601, ITU-R BT.2111 for BT.2020 in 10 bits.
    #[test]
    fn known_codes_give_the_colours_they_stand_for() {
        let [nv12, p010] = &FORMATS;
        let limited = |matrix| {
            Some(VideoCoding {
                matrix,
                range: Range::Limited,
                site: ChromaSite::Left,
            })
        };
        let eight = |[luma, cb, cr]: [u32; 3]| [luma, cb, cr].map(|code| f64::from(code) / 255.0);
        let ten = |codes: [u32; 3]| codes.map(|code| f64::from(code << 6) / 65_535.0);
        let one_code = 2.5 / 219.0;
        for (format, matrix, [luma, cb, cr], colour) in [
            (nv12, Matrix::Bt709, eight([235, 128, 128]), [1.0; 3]),
            (nv12, Matrix::Bt709, eight([16, 128, 128]), [0.0; 3]),
            (nv12, Matrix::Bt709, eight([63, 102, 240]), [1.0, 0.0, 0.0]),
            (nv12, Matrix::Bt709, eight([173, 42, 26]), [0.0, 1.0, 0.0]),
            (nv12, Matrix::Bt709, eight([32, 240, 118]), [0.0, 0.0, 1.0]),
            (nv12, Matrix::Bt601, eight([81, 90, 240]), [1.0, 0.0, 0.0]),
            (nv12, Matrix::Bt601, eight([145, 54, 34]), [0.0, 1.0, 0.0]),
            (nv12, Matrix::Bt601, eight([41, 240, 110]), [0.0, 0.0, 1.0]),
            (p010, Matrix::Bt2020, ten([940, 512, 512]), [1.0; 3]),
            (p010, Matrix::Bt2020, ten([294, 387, 960]), [1.0, 0.0, 0.0]),
            (p010, Matrix::Bt2020, ten([658, 189, 100]), [0.0, 1.0, 0.0]),
            (p010, Matrix::Bt2020, ten([116, 960, 476]), [0.0, 0.0, 1.0]),
        ] {
            let numbers = format.numbers(limited(matrix));
            let what = format!("{matrix:?}, {luma}, {cb}, {cr}");
            assert_near(shown(&numbers, luma, [cb, cr]), colour, one_code, &what);
        }
    }

    #[test]
    fn a_full_range_goes_from_the_lowest_code_to_the_highest() {
        for (format, highest, grey) in [
            (&FORMATS[0], 1.0, 128.0 / 255.0),
            (&FORMATS[1], 65_472.0 / 65_535.0, 32_768.0 / 65_535.0),
        ] {
            let numbers = format.numbers(Some(VideoCoding {
                matrix: Matrix::Bt601,
                range: Range::Full,
                site: ChromaSite::Centre,
            }));
            assert_near(shown(&numbers, 0.0, [grey; 2]), [0.0; 3], 1e-6, "black");
            assert_near(shown(&numbers, highest, [grey; 2]), [1.0; 3], 1e-6, "white");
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
