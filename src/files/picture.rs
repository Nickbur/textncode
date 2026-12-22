//! Pictures (spec 5.4): which files are some, and how large they are. Nothing is
//! decoded here but the first bytes.

use super::human_size;
use regex::Regex;
use std::io::Cursor;
use std::path::Path;
use std::sync::{Arc, LazyLock};

/// More pixels than this take gigabytes of memory to show.
const MOST_PIXELS: u64 = 120_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Png,
    Jpeg,
    Webp,
    Gif,
    Bmp,
    Tiff,
    Ico,
    Svg,
}

const KINDS: [(Kind, &str, &[&str]); 8] = [
    (Kind::Png, "PNG", &["png"]),
    (Kind::Jpeg, "JPEG", &["jpg", "jpeg", "jfif"]),
    (Kind::Webp, "WebP", &["webp"]),
    (Kind::Gif, "GIF", &["gif"]),
    (Kind::Bmp, "BMP", &["bmp"]),
    (Kind::Tiff, "TIFF", &["tif", "tiff"]),
    (Kind::Ico, "ICO", &["ico"]),
    (Kind::Svg, "SVG", &["svg"]),
];

impl Kind {
    /// The kind a name promises.
    pub fn of(name: &str) -> Option<Kind> {
        let ending = Path::new(name).extension()?.to_str()?.to_lowercase();
        let known = KINDS.iter().find(|(.., all)| all.contains(&&*ending));
        known.map(|(kind, ..)| *kind)
    }

    fn label(self) -> &'static str {
        let known = KINDS.iter().find(|(kind, ..)| *kind == self);
        known.map_or("", |(_, label, _)| label)
    }

    fn format(self) -> Option<image::ImageFormat> {
        Some(match self {
            Kind::Png => image::ImageFormat::Png,
            Kind::Jpeg => image::ImageFormat::Jpeg,
            Kind::Webp => image::ImageFormat::WebP,
            Kind::Gif => image::ImageFormat::Gif,
            Kind::Bmp => image::ImageFormat::Bmp,
            Kind::Tiff => image::ImageFormat::Tiff,
            Kind::Ico => image::ImageFormat::Ico,
            Kind::Svg => return None,
        })
    }
}

/// A picture that can be shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub kind: Kind,
    pub bytes: Arc<Vec<u8>>,
    pub width: u32,
    pub height: u32,
}

impl Picture {
    /// Look at the head of a file; says why it can't be shown.
    pub fn read(kind: Kind, bytes: Vec<u8>) -> Result<Picture, &'static str> {
        let size = match kind.format() {
            Some(format) => {
                let reader = image::ImageReader::with_format(Cursor::new(&bytes), format);
                reader.into_dimensions().ok()
            }
            None => svg_size(&String::from_utf8_lossy(&bytes)),
        };
        let Some((width, height)) = size.filter(|(width, height)| *width > 0 && *height > 0) else {
            return Err("This picture can't be read");
        };
        if u64::from(width) * u64::from(height) > MOST_PIXELS {
            return Err("This picture is too large to show");
        }
        Ok(Picture {
            kind,
            bytes: Arc::new(bytes),
            width,
            height,
        })
    }

    /// "512 x 512, 14.2 KB, PNG".
    pub fn said(&self) -> String {
        format!(
            "{} x {}, {}, {}",
            self.width,
            self.height,
            human_size(self.bytes.len() as u64),
            self.kind.label()
        )
    }
}

/// The size an SVG asks for: its own, or that of its picture area.
fn svg_size(text: &str) -> Option<(u32, u32)> {
    static HEAD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<svg\b[^>]*>").expect("a constant"));
    static LENGTH: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"\s(width|height)\s*=\s*["']\s*([\d.]+)\s*(?:px)?\s*["']"#)
            .expect("a constant")
    });
    static AREA: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"\sviewBox\s*=\s*["']\s*[-\d.]+[\s,]+[-\d.]+[\s,]+([\d.]+)[\s,]+([\d.]+)"#)
            .expect("a constant")
    });
    let head = HEAD.find(text)?.as_str();
    let whole = |number: &str| Some((number.parse::<f32>().ok()?.round() as u32).max(1));
    let own = |name: &str| {
        let mut lengths = LENGTH.captures_iter(head);
        lengths
            .find(|found| &found[1] == name)
            .and_then(|found| whole(&found[2]))
    };
    let area = AREA
        .captures(head)
        .and_then(|found| Some((whole(&found[1])?, whole(&found[2])?)));
    // Without any size a browser takes this one.
    let usual = area.unwrap_or((300, 150));
    Some((
        own("width").unwrap_or(usual.0),
        own("height").unwrap_or(usual.1),
    ))
}

#[cfg(test)]
pub fn sample(width: u32, height: u32, colour: [u8; 4]) -> Vec<u8> {
    let picture = image::RgbaImage::from_pixel(width, height, image::Rgba(colour));
    let mut bytes = Cursor::new(Vec::new());
    picture
        .write_to(&mut bytes, image::ImageFormat::Png)
        .expect("written to memory");
    bytes.into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_tells_the_kind() {
        assert_eq!(Kind::of("a/logo.PNG"), Some(Kind::Png));
        assert_eq!(Kind::of("photo.jpeg"), Some(Kind::Jpeg));
        assert_eq!(Kind::of("icon.svg"), Some(Kind::Svg));
        assert_eq!(Kind::of("a.rs"), None);
        assert_eq!(Kind::of("png"), None);
        for (kind, _, endings) in KINDS {
            assert_eq!(Kind::of(&format!("a.{}", endings[0])), Some(kind));
            assert!(!kind.label().is_empty());
            assert_eq!(kind.format().is_none(), kind == Kind::Svg);
        }
    }

    #[test]
    fn a_picture_tells_its_size() {
        let picture = Picture::read(Kind::Png, sample(40, 30, [1, 2, 3, 255])).unwrap();
        assert_eq!((picture.width, picture.height), (40, 30));
        assert!(picture.said().starts_with("40 x 30, ") && picture.said().ends_with(", PNG"));
        assert_eq!(
            Picture::read(Kind::Png, b"no picture".to_vec()),
            Err("This picture can't be read")
        );
        // The head of a bitmap that would fill the memory.
        let mut huge = b"BM\0\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0".to_vec();
        huge.extend(60_000u32.to_le_bytes());
        huge.extend(60_000u32.to_le_bytes());
        huge.extend([1, 0, 24, 0]);
        huge.extend([0; 24]);
        assert_eq!(
            Picture::read(Kind::Bmp, huge),
            Err("This picture is too large to show")
        );
    }

    #[test]
    fn sizes_beyond_the_largest_number_are_too_large() {
        for size in ["65536", "99999999999"] {
            let svg = format!("<svg width=\"{size}\" height=\"{size}\"></svg>");
            assert_eq!(
                Picture::read(Kind::Svg, svg.into_bytes()),
                Err("This picture is too large to show")
            );
        }
    }

    #[test]
    fn an_svg_has_the_size_it_asks_for() {
        assert_eq!(
            svg_size(r#"<svg width="24px" height="16">"#),
            Some((24, 16))
        );
        assert_eq!(
            svg_size("<?xml?>\n<svg\n viewBox='0 0 48.4 48'>"),
            Some((48, 48))
        );
        assert_eq!(
            svg_size(r#"<svg viewBox="0 0 20 10" width="100%" stroke-width="2">"#),
            Some((20, 10))
        );
        assert_eq!(svg_size("<svg>"), Some((300, 150)));
        assert_eq!(svg_size("<html>"), None);
    }
}
