use crate::tree::compressed;
use lopdf::{ObjectId, dictionary};

pub struct PdfImage {
    width: u32,
    height: u32,
    rgb: Vec<u8>,
    /// Only if some of it is see-through.
    alpha: Option<Vec<u8>>,
}

impl PdfImage {
    pub fn from_png(bytes: &[u8]) -> Option<Self> {
        let pixmap = tiny_skia::Pixmap::decode_png(bytes).ok()?;
        let pixels = pixmap.pixels();
        let mut rgb = Vec::with_capacity(pixels.len() * 3);
        for c in pixels.iter().map(|c| c.demultiply()) {
            rgb.extend([c.red(), c.green(), c.blue()]);
        }
        let see_through = pixels.iter().any(|c| c.alpha() < 255);
        Some(Self {
            width: pixmap.width(),
            height: pixmap.height(),
            rgb,
            alpha: see_through.then(|| pixels.iter().map(|c| c.alpha()).collect()),
        })
    }

    pub(crate) fn add_to(self, pdf: &mut lopdf::Document) -> ObjectId {
        let image = |color_space: &str, data: Vec<u8>| {
            let dict = dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => self.width,
                "Height" => self.height,
                "ColorSpace" => color_space,
                "BitsPerComponent" => 8,
            };
            compressed(dict, data)
        };
        let mut stream = image("DeviceRGB", self.rgb);
        if let Some(alpha) = self.alpha {
            let mask = pdf.add_object(image("DeviceGray", alpha));
            stream.dict.set("SMask", mask);
        }
        pdf.add_object(stream)
    }
}
