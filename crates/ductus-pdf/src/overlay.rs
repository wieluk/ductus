//! The app lays text boxes out into a matching PDF drawn over the pages, so text stays vector text.

use crate::Error;
use crate::annot::PageGeometry;
use crate::pictures::{draw_on_page, draw_ops, fresh_xobject_name, own_resources};
use ductus_core::UNITS_PER_POINT;
use kurbo::Point;
use lopdf::content::Operation;
use lopdf::{Object, ObjectId, Stream, dictionary};

/// A page of the overlay as a form XObject, and its height in points.
#[derive(Clone, Copy)]
pub(crate) struct PageForm {
    pub(crate) id: ObjectId,
    height: f64,
}

impl PageForm {
    /// Draws it over the whole page.
    pub(crate) fn ops(&self, name: &str, geometry: &PageGeometry) -> Vec<Operation> {
        // Form space: points, y up. Display: document units, y down.
        let shown = |x: f64, y: f64| {
            geometry.to_user(Point::new(
                x * UNITS_PER_POINT,
                (self.height - y) * UNITS_PER_POINT,
            ))
        };
        let origin = shown(0.0, 0.0);
        let x_axis = (shown(1.0, 0.0) - origin).to_point();
        let y_axis = (shown(0.0, 1.0) - origin).to_point();
        draw_ops(name, origin, x_axis, y_axis)
    }
}

/// Adds the overlay's pages that `wanted` picks to `pdf`, with only the objects they need.
pub(crate) fn add_page_forms(
    pdf: &mut lopdf::Document,
    overlay: &[u8],
    wanted: impl Fn(usize) -> bool,
) -> Result<Vec<Option<PageForm>>, Error> {
    let mut over = lopdf::Document::load_mem(overlay)?;
    over.renumber_objects_with(pdf.max_id + 1);

    let mut forms = Vec::new();
    for (index, page) in over.get_pages().into_values().enumerate() {
        if !wanted(index) {
            forms.push(None);
            continue;
        }
        let (w, h) = PageGeometry::of(&over, page).size();
        let content = over.get_page_content(page);
        let resources = own_resources(&over, page);
        let mut form = Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Form",
                "BBox" => vec![0.into(), 0.into(), Object::Real(w as f32), Object::Real(h as f32)],
                "Resources" => resources,
            },
            content,
        );
        // Uncompressed is still valid, just larger.
        let _ = form.compress();
        let id = over.add_object(form);
        forms.push(Some(PageForm { id, height: h }));
    }
    // The overlay's own page tree goes: only what the forms use stays.
    let used: Vec<Object> = forms.iter().flatten().map(|f| f.id.into()).collect();
    over.trailer = dictionary! { "Root" => used };
    over.prune_objects();
    pdf.max_id = pdf.max_id.max(over.max_id);
    pdf.objects.extend(over.objects);
    Ok(forms)
}

pub fn overlay_pages(base: &[u8], overlay: &[u8]) -> Result<Vec<u8>, Error> {
    let mut pdf = lopdf::Document::load_mem(base)?;
    let forms = add_page_forms(&mut pdf, overlay, |_| true)?;

    let pages: Vec<ObjectId> = pdf.get_pages().into_values().collect();
    for (&page, form) in pages.iter().zip(forms.iter().flatten()) {
        let geometry = PageGeometry::of(&pdf, page);
        let name = fresh_xobject_name(&pdf, page, "DxText", &mut Vec::new());
        let ops = form.ops(&name, &geometry);
        draw_on_page(&mut pdf, page, vec![(name, form.id)], ops)?;
    }
    let mut out = Vec::with_capacity(base.len() + overlay.len());
    pdf.save_to(&mut out)?;
    Ok(out)
}
