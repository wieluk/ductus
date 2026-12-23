use crate::Error;
use crate::content::{draw, picture_at};
use crate::tree::{PageGeometry, PageParts, compressed, page_ids, saved};
use ductus_core::{Document, ItemRef};
use kurbo::Affine;
use lopdf::{Dictionary, ObjectId, dictionary};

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

pub struct PagePicture {
    pub page: usize,
    /// From a unit square with y up to the page, in document units.
    pub at: Affine,
    pub image: PdfImage,
}

pub fn pictures_by_page(
    doc: &Document,
    image: &dyn Fn(&str) -> Option<PdfImage>,
) -> Vec<PagePicture> {
    let sheets = ductus_core::stack_sheets(doc.pdf_sheets());
    doc.images()
        .iter()
        .filter_map(|picture| {
            let page = ItemRef::Image(picture).sheet(&sheets)?;
            let (x, y, _, _) = sheets[page];
            Some(PagePicture {
                page,
                at: Affine::translate((-x, -y)) * picture_at(picture),
                image: image(&picture.source)?,
            })
        })
        .collect()
}

pub(crate) fn add_to_pdf(bytes: &[u8], mut pictures: Vec<PagePicture>) -> Result<Vec<u8>, Error> {
    let mut pdf = lopdf::Document::load_mem(bytes)?;
    pictures.sort_by_key(|p| p.page);
    let mut pictures = pictures.into_iter().peekable();
    for (index, page) in page_ids(&pdf).into_iter().enumerate() {
        let mut on_page = std::iter::from_fn(|| pictures.next_if(|p| p.page == index)).peekable();
        if on_page.peek().is_none() {
            continue;
        }
        let to_user = PageGeometry::of(&pdf, page).to_user();
        let mut parts = PageParts::of(&pdf, page);
        let mut content = String::new();
        for picture in on_page {
            let name = parts.add("DxIm", picture.image.add_to(&mut pdf));
            draw(&mut content, &name, to_user * picture.at);
        }
        parts.draw(&mut pdf, Dictionary::new(), &content);
        parts.write(pdf.get_dictionary_mut(page)?);
    }
    saved(&mut pdf)
}
