//! The app lays text boxes out into a matching PDF drawn over the pages, so text stays vector text.

use crate::Error;
use crate::tree::{PageGeometry, compressed, page_ids, rect_object, resources};
use ductus_core::UNITS_PER_POINT;
use kurbo::{Affine, Rect};
use lopdf::{Document, Object, ObjectId, dictionary};

/// A page of the overlay as a form XObject, and its height in points.
#[derive(Clone, Copy)]
pub(crate) struct PageForm {
    pub(crate) id: ObjectId,
    height: f64,
}

impl PageForm {
    /// Over the whole page.
    pub(crate) fn at(&self, geometry: &PageGeometry) -> Affine {
        // From points with y up to document units with y down.
        let shown = Affine::new([1.0, 0.0, 0.0, -1.0, 0.0, self.height]);
        geometry.to_user() * shown.then_scale(UNITS_PER_POINT)
    }
}

/// Adds the overlay's pages to `pdf`, with only the objects they need.
pub(crate) fn add_page_forms(pdf: &mut Document, overlay: &[u8]) -> Result<Vec<PageForm>, Error> {
    let mut over = Document::load_mem(overlay)?;
    over.renumber_objects_with(pdf.max_id + 1);
    let mut forms = Vec::new();
    for page in page_ids(&over) {
        let size = PageGeometry::of(&over, page).area.size();
        let form = dictionary! {
            "Type" => "XObject",
            "Subtype" => "Form",
            "BBox" => rect_object(Rect::from_origin_size((0.0, 0.0), size)),
            "Resources" => resources(&over, page).cloned().unwrap_or_default(),
        };
        let form = compressed(form, over.get_page_content(page));
        let id = over.add_object(form);
        forms.push(PageForm {
            id,
            height: size.height,
        });
    }
    // The overlay's own page tree goes: only what the forms use stays.
    let used: Vec<Object> = forms.iter().map(|f| f.id.into()).collect();
    over.trailer = dictionary! { "Root" => used };
    over.prune_objects();
    pdf.max_id = pdf.max_id.max(over.max_id);
    pdf.objects.extend(over.objects);
    Ok(forms)
}
