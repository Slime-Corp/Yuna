//! What a client says of how a video's picture is coded. The picture gives a luma, and a chroma of two
//! numbers that several pixels may share, rather than red, green and blue: what turns one into the other
//! is not in its codes, and is told apart.

/// What a client says of a picture's codes. Where it says nothing, whoever draws the picture goes by the
/// habit of its format.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VideoCoding {
    /// How red, green and blue were weighed into luma, and which codes hold them.
    pub codes: Option<(Matrix, Range)>,
    /// Where a chroma that four pixels share was taken.
    pub site: Option<ChromaSite>,
}

/// How much of luma is red, green and blue: the matrix coefficients of ITU-T H.273.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Matrix {
    /// BT.601: television's and DVD's.
    Bt601,
    /// BT.709: high definition's.
    Bt709,
    /// BT.2020's and BT.2100's, of non-constant luminance: ultra high definition's.
    Bt2020,
}

impl Matrix {
    /// The parts of red and of blue in luma; the rest is green.
    pub fn red_and_blue(self) -> [f64; 2] {
        match self {
            Matrix::Bt601 => [0.299, 0.114],
            Matrix::Bt709 => [0.2126, 0.0722],
            Matrix::Bt2020 => [0.2627, 0.0593],
        }
    }
}

/// Which codes hold a picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Range {
    /// Luma from 16 to 235 and chroma from 16 to 240, in 8 bits: most videos.
    Limited,
    /// Every code.
    Full,
}

/// Where the chroma that two columns and two rows of pixels share was taken: H.273's
/// `Chroma420SampleLocType`, by number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChromaSite {
    /// On the left column, between the rows: MPEG-2's, H.264's and most videos'.
    Left = 0,
    /// Amid the four: JPEG's and MPEG-1's.
    Centre = 1,
    /// On the first pixel: ultra high definition's.
    TopLeft = 2,
    /// Between the columns, on the first row.
    Top = 3,
    /// On the left column, on the second row.
    BottomLeft = 4,
    /// Between the columns, on the second row.
    Bottom = 5,
}

impl ChromaSite {
    /// Every one, by number.
    pub const ALL: [ChromaSite; 6] = [
        ChromaSite::Left,
        ChromaSite::Centre,
        ChromaSite::TopLeft,
        ChromaSite::Top,
        ChromaSite::BottomLeft,
        ChromaSite::Bottom,
    ];

    /// How far right of the first pixel's centre, and below it, in halves of a pixel.
    pub fn half_pixels(self) -> [u32; 2] {
        match self {
            ChromaSite::Left => [0, 1],
            ChromaSite::Centre => [1, 1],
            ChromaSite::TopLeft => [0, 0],
            ChromaSite::Top => [1, 0],
            ChromaSite::BottomLeft => [0, 2],
            ChromaSite::Bottom => [1, 2],
        }
    }
}
